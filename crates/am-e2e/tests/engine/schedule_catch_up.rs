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
use am_store::{NOTICE_FIRE_SKIPPED, PAUSED_BUDGET, Reader, TriggerRow, WriteCommand};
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

/// The open notices of skipped catch-up fires, oldest first, as (body,
/// untrusted detail).
fn notices(s: &Shared) -> Vec<(String, String)> {
    let mut out: Vec<(String, String)> = Reader::open(&s.db)
        .unwrap()
        .open_notices()
        .unwrap()
        .into_iter()
        .filter(|n| n.kind == NOTICE_FIRE_SKIPPED)
        .map(|n| {
            let am_domain::UntrustedContent::Text(detail) = n.detail.content() else {
                panic!("a text detail");
            };
            (n.body, detail.to_string())
        })
        .collect();
    out.reverse();
    out
}

/// Exactly one notice, its body opening with `head`.
fn one_notice(s: &Shared, head: &str) -> (String, String) {
    let found = notices(s);
    assert_eq!(found.len(), 1, "{found:#?}");
    assert!(found[0].0.starts_with(head), "`{head}`: {}", found[0].0);
    found[0].clone()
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
    assert!(notices(&r.s).is_empty(), "nothing was skipped");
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
    let (_, detail) = one_notice(&r.s, "3 missed; ran the newest 1; skipped 2.");
    assert!(
        detail.contains("2026-12-15T08:00:00.000Z") && detail.contains("2026-12-17T08:00:00.000Z"),
        "{detail}"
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
    one_notice(&r.s, "1 missed; ran none; skipped 1.");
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
    assert!(notices(&r.s).is_empty(), "nothing was skipped");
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
    let (body, _) = one_notice(&r.s, "2 missed; ran none; skipped 2.");
    let run = runs_of(&r.s.db, WF)[0].id.clone();
    assert!(body.contains(&run), "names the run in the way: {body}");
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
    one_notice(&r.s, "26 missed; ran the newest 10; skipped 16.");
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

/// Past the 10,000 missed times the walk counts, the notice says "at
/// least", and the ten that run are still the newest.
#[tokio::test]
async fn past_the_walks_bound_the_newest_ten_run_and_the_count_is_a_lower_bound() {
    let mut r = rig(policy("* * * * *", CatchUp::All), hanging()).await;
    r.wake("2026-12-22T12:00:00Z").await;
    let fires = fired_for(&r.s);
    assert_eq!(fires.len(), 10, "{fires:?}");
    assert_eq!(fires[0], "2026-12-22T11:51:00.000Z");
    assert_eq!(fires[9], "2026-12-22T12:00:00.000Z");
    one_notice(
        &r.s,
        "At least 10000 missed; ran the newest 10; skipped at least 9990.",
    );
    r.driver.cancel_all();
    r.driver.settle();
}

/// A schedule resumed while Stop everything holds: its missed fires are
/// skipped and said in a notice.
#[tokio::test]
async fn a_catch_up_skipped_by_the_stop_hold_is_said_in_a_notice() {
    let mut r = rig(policy(DAILY_8, CatchUp::All), texts(&[])).await;
    r.s.store
        .writer()
        .exec(owner(), WriteCommand::SetGlobalStop { nonce: None })
        .unwrap();
    resume_trigger(&r.s.store, &r.id, MONDAY);
    r.wake("2026-12-16T10:00:00Z").await;
    assert!(runs(&r.s).is_empty());
    let (body, _) = one_notice(&r.s, "2 missed; ran none; skipped 2.");
    assert!(body.contains("Stop everything"), "{body}");
}

/// The fires a release skips (due during the hold) are said too.
#[tokio::test]
async fn the_fires_a_release_skips_are_said_in_a_notice() {
    let r = rig(policy(DAILY_8, CatchUp::Once), texts(&[])).await;
    r.s.store
        .writer()
        .exec(owner(), WriteCommand::SetGlobalStop { nonce: None })
        .unwrap();
    resume_trigger(&r.s.store, &r.id, MONDAY);
    am_engine::scheduler::release_stop(
        &r.s.store,
        owner(),
        "2026-12-16T10:00:00Z".parse().unwrap(),
    )
    .unwrap();
    let (body, _) = one_notice(&r.s, "2 missed; ran none; skipped 2.");
    assert!(body.contains("Stop everything"), "{body}");
}

/// A driver that refuses every start.
struct Refusing;

impl am_domain::RunDriver for Refusing {
    fn start(
        &self,
        _: am_domain::RunStartRequest,
    ) -> am_domain::BoxFuture<Result<am_domain::RunStarted, am_domain::RunDriverError>> {
        Box::pin(async { Err(am_domain::RunDriverError("no key for the seat".into())) })
    }
    fn start_queued(
        &self,
        _: String,
    ) -> am_domain::BoxFuture<Result<Option<String>, am_domain::RunDriverError>> {
        Box::pin(async { Ok(None) })
    }
    fn driving(&self) -> Vec<String> {
        Vec::new()
    }
    fn cancel_all(&self) {}
}

/// A catch-up whose run cannot start: the notice says so, with the words
/// of the refusal only in its untrusted detail.
#[tokio::test]
async fn a_catch_up_that_cannot_start_is_said_in_a_notice() {
    let s = shared();
    let clock = FakeClock::at(MONDAY);
    let config = Config::valid(vec![policy(DAILY_8, CatchUp::Once)]);
    let mut l = schedule_loop(&s.store, &clock, Arc::new(Refusing), &config);
    tick(&mut l).await;
    resume_trigger(&s.store, &entry(&s.db, WF, 0).id, MONDAY);
    clock.set("2026-12-15T14:00:00Z");
    tick(&mut l).await;
    let (body, detail) = one_notice(&s, "1 missed; ran none; skipped 1.");
    assert!(!body.contains("no key for the seat"), "{body}");
    assert!(detail.contains("no key for the seat"), "{detail}");
}

/// The writer's own case: the schedule was paused after its first
/// catch-up run started, so the others are not queued, and it says so.
#[tokio::test]
async fn fires_not_queued_because_the_schedule_was_paused_are_said_in_a_notice() {
    let r = rig(policy(DAILY_8, CatchUp::All), texts(&[])).await;
    am_engine::scheduler::pause_trigger(&r.s.store, owner(), &r.id).unwrap();
    let at = |day: u32| am_store::CatchUpRun {
        run_id: am_store::new_id(),
        scheduled_for: format!("2026-12-{day}T08:00:00.000Z"),
    };
    r.s.store
        .writer()
        .exec(
            scheduler(),
            WriteCommand::RecordCatchUp {
                trigger_id: r.id.clone(),
                first: at(15),
                queued: vec![at(16)],
                dropped: None,
                missed: am_store::MissedFires {
                    count: 2,
                    at_least: false,
                    first: "2026-12-15T08:00:00.000Z".into(),
                    last: "2026-12-16T08:00:00.000Z".into(),
                },
                next_fire: "2026-12-17T08:00:00.000Z".into(),
            },
        )
        .unwrap();
    one_notice(&r.s, "2 missed; ran 1; skipped 1.");
}

/// Epic connectors-sources story 39 (DR-611; AD-20): a stop that could not be
/// saved lands after the first catch-up run started and before the loop
/// records it: the others are not queued, so none starts after the restart.
#[tokio::test]
async fn fires_are_not_queued_once_a_stop_that_was_not_saved_holds() {
    let r = rig(policy(DAILY_8, CatchUp::All), texts(&[])).await;
    rusqlite::Connection::open(&r.s.db)
        .unwrap()
        .execute_batch(
            "CREATE TRIGGER no_stop BEFORE INSERT ON global_stop
             BEGIN SELECT RAISE(ABORT, 'test fault: this commit fails'); END;",
        )
        .unwrap();
    let writer = r.s.store.writer();
    writer
        .exec(
            owner(),
            am_store::WriteCommand::SetGlobalStop { nonce: None },
        )
        .unwrap_err();
    let at = |day: u32| am_store::CatchUpRun {
        run_id: am_store::new_id(),
        scheduled_for: format!("2026-12-{day}T08:00:00.000Z"),
    };
    let queued = vec![at(16), at(17)];
    let record = am_store::WriteCommand::RecordCatchUp {
        trigger_id: r.id.clone(),
        first: at(15),
        queued: queued.clone(),
        dropped: None,
        missed: am_store::MissedFires {
            count: 3,
            at_least: false,
            first: "2026-12-15T08:00:00.000Z".into(),
            last: "2026-12-17T08:00:00.000Z".into(),
        },
        next_fire: "2026-12-18T08:00:00.000Z".into(),
    };
    writer.exec(scheduler(), record).unwrap();

    let reader = am_store::Reader::open(&r.s.db).unwrap();
    for run in &queued {
        let row = reader.run(&run.run_id).unwrap();
        assert!(row.is_none(), "it was queued: {row:#?}");
    }
    let skipped: Vec<serde_json::Value> = skips(&r.s.db)
        .iter()
        .map(|e| e["args"]["scheduled_for"].clone())
        .collect();
    assert_eq!(
        skipped,
        ["2026-12-16T08:00:00.000Z", "2026-12-17T08:00:00.000Z"]
    );
    one_notice(&r.s, "3 missed; ran 1; skipped 2.");
}

/// Only three missed times past the 10,000 counted: the newest ten still
/// run, seven of them from among the counted ones.
#[tokio::test]
async fn just_past_the_walks_bound_ten_fires_still_run() {
    let mut r = rig(policy("* * * * *", CatchUp::All), hanging()).await;
    r.wake("2026-12-21T10:43:00Z").await;
    let fires = fired_for(&r.s);
    assert_eq!(fires.len(), 10, "{fires:?}");
    assert_eq!(fires[0], "2026-12-21T10:34:00.000Z");
    assert_eq!(fires[9], "2026-12-21T10:43:00.000Z");
    one_notice(
        &r.s,
        "At least 10000 missed; ran the newest 10; skipped at least 9990.",
    );
    r.driver.cancel_all();
    r.driver.settle();
}

/// On-time fires skipped because the workflow is busy are said in a
/// notice too: one while it is open, not one per fire.
#[tokio::test]
async fn on_time_fires_skipped_while_the_workflow_is_busy_are_said_in_one_notice() {
    let mut r = rig(policy(DAILY_8, CatchUp::Once), hanging()).await;
    r.wake("2026-12-15T08:00:01Z").await;
    assert!(notices(&r.s).is_empty(), "the first fire ran");
    let run = runs_of(&r.s.db, WF)[0].id.clone();
    r.wake("2026-12-16T08:00:01Z").await;
    r.wake("2026-12-17T08:00:01Z").await;
    let (body, _) = one_notice(&r.s, "The fire of 2026-12-16T08:00:00.000Z was skipped");
    assert!(body.contains(&run), "names the run in the way: {body}");
    assert!(body.contains("2026-12-16T08:00:00.000Z"), "{body}");
    r.driver.cancel_all();
    r.driver.settle();
}

/// An on-time fire that comes due while Stop everything holds.
#[tokio::test]
async fn an_on_time_fire_skipped_by_the_stop_hold_is_said_in_a_notice() {
    let mut r = rig(policy(DAILY_8, CatchUp::Once), texts(&[])).await;
    r.s.store
        .writer()
        .exec(owner(), WriteCommand::SetGlobalStop { nonce: None })
        .unwrap();
    resume_trigger(&r.s.store, &r.id, MONDAY);
    r.wake("2026-12-15T08:00:01Z").await;
    let (body, _) = one_notice(&r.s, "The fire of 2026-12-15T08:00:00.000Z was skipped");
    assert!(body.contains("Stop everything"), "{body}");
}

/// An on-time fire whose run cannot start.
#[tokio::test]
async fn an_on_time_fire_that_cannot_start_is_said_in_a_notice() {
    let s = shared();
    let clock = FakeClock::at(MONDAY);
    let config = Config::valid(vec![policy(DAILY_8, CatchUp::Once)]);
    let mut l = schedule_loop(&s.store, &clock, Arc::new(Refusing), &config);
    tick(&mut l).await;
    resume_trigger(&s.store, &entry(&s.db, WF, 0).id, MONDAY);
    clock.set("2026-12-15T08:00:01Z");
    tick(&mut l).await;
    one_notice(&s, "The fire of 2026-12-15T08:00:00.000Z was skipped");
}
