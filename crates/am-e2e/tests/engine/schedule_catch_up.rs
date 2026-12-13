//! Epic 4 story 5, catch-up after sleep (ticket verify; R2; AD-18, AD-19,
//! AD-20): the clock jumps across fire times and each trigger's catch-up
//! policy is applied from persisted state. `once` starts one run, `skip`
//! starts none and logs the missed fires, `all` queues one run per missed
//! fire in order; a catch-up run records origin `catch-up`; a paused
//! trigger never catches up; DST follows croner's documented semantics
//! (Asia/Kolkata and America/New_York).
//!
//! FakeClock and FakeLlm only; no network, no key. Written before the code
//! (2026-12-13).
#![forbid(unsafe_code)]

#[path = "support/mod.rs"]
mod support;

#[path = "support/schedule.rs"]
mod schedule;

use std::sync::Arc;

use am_domain::RunDriver;
use am_engine::scheduler::{CatchUp, FireKind, MAX_CATCH_UP_RUNS, ScheduleSpec, due, next_after};
use am_store::{PAUSED_BUDGET, Reader, TriggerRow, WriteCommand};
use am_testkit::FakeClock;
use jiff::Timestamp;
use schedule::*;
use serde_json::Value;
use support::*;

const DAILY_8: &str = "0 8 * * *";

fn policy(cron: &str, catch_up: CatchUp) -> ScheduleSpec {
    ScheduleSpec {
        catch_up,
        ..spec(WF, 0, cron)
    }
}

/// The runs of the workflow, oldest first, as (origin, status).
fn runs(s: &Shared) -> Vec<(String, String)> {
    let reader = Reader::open(&s.db).unwrap();
    let mut out: Vec<(String, String)> = runs_of(&s.db, WF)
        .into_iter()
        .map(|r| {
            let origin = reader.run_origin(&r.id).unwrap().unwrap().origin;
            (origin, r.status)
        })
        .collect();
    out.reverse();
    out
}

fn fired(s: &Shared) -> Vec<Value> {
    journal(&s.db).entries("trigger.fired")
}

/// The `scheduled_for` of each `trigger.fired` entry, in audit order.
fn fired_for(s: &Shared) -> Vec<String> {
    fired(s)
        .iter()
        .map(|e| e["args"]["scheduled_for"].as_str().unwrap().to_string())
        .collect()
}

struct Rig {
    s: Shared,
    clock: Arc<FakeClock>,
    driver: Arc<FakeDriver>,
    l: am_engine::scheduler::ScheduleLoop,
    id: String,
}

/// A resumed schedule `spec` on Monday noon (UTC), its model `provider`.
async fn rig(spec: ScheduleSpec, provider: Arc<dyn am_domain::LlmProvider>) -> Rig {
    let s = shared();
    let clock = FakeClock::at(MONDAY);
    let config = Config::valid(vec![spec]);
    let driver = FakeDriver::new(&s.db).with(one_step(provider));
    let mut l = schedule_loop(&s.store, &clock, driver.clone(), &config);
    tick(&mut l).await;
    let id = entry(&s.db, WF, 0).id;
    resume_trigger(&s.store, &id, MONDAY);
    Rig {
        s,
        clock,
        driver,
        l,
        id,
    }
}

impl Rig {
    async fn wake(&mut self, at: &str) {
        self.clock.set(at);
        tick(&mut self.l).await;
    }
}

/// Verify: a 26 h jump across the Tuesday 08:00 fire: `once` starts exactly
/// one run, origin `catch-up`, as `System(scheduler)`, and nothing more on
/// the next tick.
#[tokio::test]
async fn once_starts_exactly_one_catch_up_run_after_a_26_hour_jump() {
    let mut r = rig(policy(TUESDAY_8, CatchUp::Once), texts(&["done"])).await;
    r.wake("2026-12-15T14:00:00Z").await;
    r.driver.settle();
    r.wake("2026-12-15T14:00:30Z").await;
    r.driver.settle();
    assert_eq!(runs(&r.s), [("catch-up".into(), "succeeded".into())]);
    let run = runs_of(&r.s.db, WF)[0].id.clone();
    assert_eq!(created_by(&r.s.db, &run), scheduler_json());
    assert_eq!(fired_for(&r.s), [FIRST_FIRE]);
    assert_eq!(fired(&r.s)[0]["args"]["kind"], "catch_up");
    assert_eq!(
        entry(&r.s.db, WF, 0).next_fire.as_deref(),
        Some(SECOND_FIRE)
    );
}

/// `once` over several missed fires starts one run for the latest and says
/// how many were missed.
#[tokio::test]
async fn once_over_three_missed_days_starts_one_run_for_the_latest() {
    let logs = capture();
    let mut r = rig(policy(DAILY_8, CatchUp::Once), texts(&["done"])).await;
    r.wake("2026-12-17T10:00:00Z").await;
    r.driver.settle();
    assert_eq!(runs(&r.s).len(), 1);
    assert_eq!(fired_for(&r.s), ["2026-12-17T08:00:00.000Z"]);
    let text = logs.text();
    assert!(
        text.contains("2026-12-15T08:00:00.000Z") && text.contains("missed=3"),
        "the log names what was missed:\n{text}"
    );
}

/// Verify: `skip` starts none, with a log line naming the missed fire.
#[tokio::test]
async fn skip_starts_none_and_logs_the_missed_fire() {
    let logs = capture();
    let mut r = rig(policy(TUESDAY_8, CatchUp::Skip), texts(&[])).await;
    r.wake("2026-12-15T14:00:00Z").await;
    assert!(runs(&r.s).is_empty());
    let lines = skip_lines(&logs, &r.id);
    assert!(
        lines.iter().any(|l| l.contains(FIRST_FIRE)),
        "a skip line names the missed fire: {lines:#?}"
    );
    let skipped = skips(&r.s.db);
    assert_eq!(skipped.len(), 1, "{skipped:#?}");
    assert_eq!(skipped[0]["args"]["reason"], "catch_up_skip");
    assert_eq!(skipped[0]["args"]["scheduled_for"], FIRST_FIRE);
    assert_eq!(
        entry(&r.s.db, WF, 0).next_fire.as_deref(),
        Some(SECOND_FIRE)
    );
}

/// Verify: `all` queues two runs in order for a daily trigger missed twice:
/// the first runs, the second is queued behind it and starts after it.
#[tokio::test]
async fn all_queues_one_run_per_missed_fire_in_order() {
    let mut r = rig(policy(DAILY_8, CatchUp::All), texts(&["one", "two"])).await;
    r.wake("2026-12-16T10:00:00Z").await;
    r.driver.settle();
    r.wake("2026-12-16T10:00:30Z").await;
    r.driver.settle();
    assert_eq!(
        runs(&r.s),
        [
            ("catch-up".into(), "succeeded".into()),
            ("catch-up".into(), "succeeded".into())
        ]
    );
    assert_eq!(
        fired_for(&r.s),
        ["2026-12-15T08:00:00.000Z", "2026-12-16T08:00:00.000Z"]
    );
    // Each fire names its run, oldest fire first.
    let named: Vec<String> = fired(&r.s)
        .iter()
        .map(|e| e["args"]["run_id"].as_str().unwrap().to_string())
        .collect();
    let mut oldest_first: Vec<String> = runs_of(&r.s.db, WF).into_iter().map(|r| r.id).collect();
    oldest_first.reverse();
    assert_eq!(named, oldest_first);
    assert_eq!(
        entry(&r.s.db, WF, 0).next_fire.as_deref(),
        Some("2026-12-17T08:00:00.000Z")
    );
}

/// `all` over a workflow that already has an unfinished run starts and
/// queues nothing (AD-19: a fire during an unfinished run is skipped).
#[tokio::test]
async fn all_queues_nothing_while_the_workflow_has_an_unfinished_run() {
    let mut r = rig(policy(DAILY_8, CatchUp::All), texts(&[])).await;
    r.s.store
        .writer()
        .exec(
            owner(),
            WriteCommand::QueueRun {
                run_id: am_store::new_id(),
                workflow: WF.into(),
                origin: "manual".into(),
            },
        )
        .unwrap();
    // The queued manual run would start in the same tick's queued phase;
    // the fire phase comes first and sees it unfinished.
    r.wake("2026-12-16T10:00:00Z").await;
    r.driver.settle();
    assert!(fired(&r.s).is_empty(), "{:#?}", fired(&r.s));
    assert_eq!(runs(&r.s).len(), 1, "only the manual run");
    let skipped = skips(&r.s.db);
    assert_eq!(skipped.len(), 2, "each missed fire: {skipped:#?}");
}

/// `all` is bounded: the newest [`MAX_CATCH_UP_RUNS`] missed fires run; the
/// older ones are skipped, audited and logged.
#[tokio::test]
async fn all_runs_at_most_the_newest_missed_fires() {
    assert_eq!(MAX_CATCH_UP_RUNS, 10);
    let mut r = rig(policy("0 * * * *", CatchUp::All), hanging()).await;
    r.wake("2026-12-15T14:30:00Z").await;
    // Monday 13:00 to Tuesday 14:00 is 26 missed fires.
    let all = runs(&r.s);
    assert_eq!(all.len(), 10, "{all:?}");
    assert!(all.iter().all(|(o, _)| o == "catch-up"));
    assert_eq!(
        fired_for(&r.s).first().map(String::as_str),
        Some("2026-12-15T05:00:00.000Z")
    );
    let skipped = skips(&r.s.db);
    assert_eq!(skipped.len(), 1, "{skipped:#?}");
    assert_eq!(skipped[0]["args"]["reason"], "catch_up_limit");
    assert_eq!(skipped[0]["args"]["skipped"], 16);
    assert_eq!(
        skipped[0]["args"]["scheduled_for"],
        "2026-12-14T13:00:00.000Z"
    );
    r.driver.cancel_all();
    r.driver.settle();
}

/// Verify: a trigger paused by stop starts nothing, at the wake and after
/// the release.
#[tokio::test]
async fn a_trigger_paused_by_stop_never_catches_up() {
    let mut r = rig(policy(DAILY_8, CatchUp::All), texts(&[])).await;
    r.s.store
        .writer()
        .exec(owner(), WriteCommand::SetGlobalStop { nonce: None })
        .unwrap();
    r.wake("2026-12-16T10:00:00Z").await;
    assert!(runs(&r.s).is_empty());
    am_engine::scheduler::release_stop(
        &r.s.store,
        owner(),
        "2026-12-16T10:00:00Z".parse().unwrap(),
    )
    .unwrap();
    r.wake("2026-12-16T10:00:30Z").await;
    assert!(runs(&r.s).is_empty());
    assert_eq!(entry(&r.s.db, WF, 0).state, "paused:stop");
}

/// Verify: a trigger paused by budget starts nothing; the person's resume
/// computes its next fire from then, so nothing is caught up.
#[tokio::test]
async fn a_trigger_paused_by_budget_never_catches_up() {
    let mut r = rig(policy(DAILY_8, CatchUp::Once), texts(&[])).await;
    let row = r.s.store.reader().unwrap().trigger(&r.id).unwrap().unwrap();
    r.s.store
        .writer()
        .exec(
            scheduler(),
            WriteCommand::UpsertTrigger {
                trigger: TriggerRow {
                    state: PAUSED_BUDGET.into(),
                    ..row
                },
            },
        )
        .unwrap();
    r.wake("2026-12-16T10:00:00Z").await;
    assert!(runs(&r.s).is_empty());
    resume_trigger(&r.s.store, &r.id, "2026-12-16T10:00:00Z");
    r.wake("2026-12-16T10:00:30Z").await;
    assert!(runs(&r.s).is_empty());
}

/// The still queued catch-up runs of a schedule that gets paused are
/// cancelled: a paused trigger never catches up, also not later.
#[tokio::test]
async fn pausing_a_schedule_cancels_its_queued_catch_up_runs() {
    for how in ["owner", "stop"] {
        let mut r = rig(policy(DAILY_8, CatchUp::All), hanging()).await;
        r.wake("2026-12-17T10:00:00Z").await;
        let statuses = |s: &Shared| -> Vec<String> { runs(s).into_iter().map(|r| r.1).collect() };
        assert_eq!(statuses(&r.s), ["running", "queued", "queued"], "{how}");
        match how {
            "owner" => am_engine::scheduler::pause_trigger(&r.s.store, owner(), &r.id).unwrap(),
            _ => {
                r.s.store
                    .writer()
                    .exec(owner(), WriteCommand::SetGlobalStop { nonce: None })
                    .unwrap();
            }
        }
        assert_eq!(
            statuses(&r.s),
            ["running", "cancelled", "cancelled"],
            "{how}"
        );
        r.driver.cancel_all();
        r.driver.settle();
        if how == "stop" {
            am_engine::scheduler::release_stop(
                &r.s.store,
                owner(),
                "2026-12-17T10:00:00Z".parse().unwrap(),
            )
            .unwrap();
        }
        r.wake("2026-12-17T10:00:30Z").await;
        r.driver.settle();
        assert_eq!(runs(&r.s).len(), 3, "{how}: nothing new");
        assert!(
            !r.driver.calls().iter().any(|c| c.starts_with("queued:")),
            "{how}: {:?}",
            r.driver.calls()
        );
    }
}

/// Persisted state: a catch-up after a restart (a new loop on the same
/// store) is the same, and a second loop does not repeat it.
#[tokio::test]
async fn a_restart_catches_up_from_the_persisted_state_once() {
    let s = shared();
    let clock = FakeClock::at(MONDAY);
    let config = Config::valid(vec![policy(DAILY_8, CatchUp::Once)]);
    let driver = FakeDriver::new(&s.db).with(one_step(texts(&["done"])));
    let mut l = schedule_loop(&s.store, &clock, driver.clone(), &config);
    tick(&mut l).await;
    resume_trigger(&s.store, &entry(&s.db, WF, 0).id, MONDAY);
    drop(l);
    clock.set("2026-12-16T10:00:00Z");
    for _ in 0..2 {
        let mut l = schedule_loop(&s.store, &clock, driver.clone(), &config);
        tick(&mut l).await;
        driver.settle();
    }
    assert_eq!(runs(&s), [("catch-up".into(), "succeeded".into())]);
}

fn t(s: &str) -> Timestamp {
    s.parse().unwrap()
}

/// DST, croner's documented semantics for a fixed-time job: in a spring
/// gap it runs at the first valid time after the gap; in a fall overlap it
/// runs once, at the first pass. Asia/Kolkata has neither.
#[test]
fn dst_follows_croner_for_fixed_time_schedules() {
    let ny = "America/New_York";
    // Spring forward 2026-03-08: 02:00 becomes 03:00.
    let gap = next_after("30 2 * * *", ny, t("2026-03-07T12:00:00Z")).unwrap();
    assert_eq!(gap, t("2026-03-08T07:00:00Z"), "03:00 EDT");
    let after = next_after("30 2 * * *", ny, gap).unwrap();
    assert_eq!(after, t("2026-03-09T06:30:00Z"), "02:30 EDT");
    // Fall back 2026-11-01: 02:00 becomes 01:00.
    let first = next_after("30 1 * * *", ny, t("2026-10-31T12:00:00Z")).unwrap();
    assert_eq!(
        first,
        t("2026-11-01T05:30:00Z"),
        "01:30 EDT, the first pass"
    );
    let second = next_after("30 1 * * *", ny, first).unwrap();
    assert_eq!(second, t("2026-11-02T06:30:00Z"), "not the second pass");
    // Asked from inside the second pass, the first pass is not repeated.
    let inside = next_after("30 1 * * *", ny, t("2026-11-01T06:10:00Z")).unwrap();
    assert_eq!(inside, t("2026-11-02T06:30:00Z"));
    // Kolkata: the same wall time each day.
    let k = next_after("30 2 * * *", "Asia/Kolkata", t("2026-03-07T12:00:00Z")).unwrap();
    assert_eq!(k, t("2026-03-07T21:00:00Z"));
    assert_eq!(
        next_after("30 2 * * *", "Asia/Kolkata", k).unwrap(),
        t("2026-03-08T21:00:00Z")
    );
}

/// A catch-up across each transition: the missed fires are the ones croner
/// names, one per day, none doubled.
#[test]
fn a_catch_up_across_a_dst_transition_counts_each_day_once() {
    let ny = "America/New_York";
    let (fires, next) = due(
        "30 2 * * *",
        ny,
        CatchUp::All,
        t("2026-03-07T07:30:00Z"),
        t("2026-03-09T12:00:00Z"),
    )
    .unwrap();
    assert_eq!(
        fires,
        [
            (t("2026-03-07T07:30:00Z"), FireKind::CatchUp),
            (t("2026-03-08T07:00:00Z"), FireKind::CatchUp),
            (t("2026-03-09T06:30:00Z"), FireKind::CatchUp),
        ]
    );
    assert_eq!(next, t("2026-03-10T06:30:00Z"));
    let (fires, next) = due(
        "30 1 * * *",
        ny,
        CatchUp::All,
        t("2026-10-31T05:30:00Z"),
        t("2026-11-01T12:00:00Z"),
    )
    .unwrap();
    assert_eq!(
        fires,
        [
            (t("2026-10-31T05:30:00Z"), FireKind::CatchUp),
            (t("2026-11-01T05:30:00Z"), FireKind::CatchUp),
        ]
    );
    assert_eq!(next, t("2026-11-02T06:30:00Z"));
}

/// The loop in a DST zone: a fixed 01:30 fires once across the fall-back.
#[tokio::test]
async fn the_loop_fires_once_across_a_fall_back() {
    let s = shared();
    let clock = FakeClock::at("2026-10-31T12:00:00Z");
    let config = Config::valid(vec![ScheduleSpec {
        timezone: "America/New_York".into(),
        ..spec(WF, 0, "30 1 * * *")
    }]);
    let driver = FakeDriver::new(&s.db).with(one_step(texts(&["done"])));
    let mut l = schedule_loop(&s.store, &clock, driver.clone(), &config);
    tick(&mut l).await;
    resume_trigger(&s.store, &entry(&s.db, WF, 0).id, "2026-10-31T12:00:00Z");
    for at in [
        "2026-11-01T05:30:00Z",
        "2026-11-01T06:30:00Z",
        "2026-11-01T07:00:00Z",
    ] {
        clock.set(at);
        tick(&mut l).await;
        driver.settle();
    }
    assert_eq!(runs(&s), [("scheduled".into(), "succeeded".into())]);
}
