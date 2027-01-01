//! Trust test, RULE-11 (epic org-seats-ui story 38; DR-494; AD-8, AD-20,
//! AD-28): what Stop everything still owes, and what it leaves alone.
//!
//! - A server that restarts while the stop holds cancels the runs that wait
//!   for a person, as the stop itself did (the cancels were owed in memory
//!   only). A run begun after that first look is a person's own and stays.
//! - A cancel that fails is tried a limited number of times, and not at all
//!   after a release.
//! - What a stop leaves alone is pinned, not changed: a queued run that no
//!   paused schedule owns and no hand-off made (epic connectors-sources story
//!   46: that one is cancelled, see `schedule_loop_work.rs`) stays queued
//!   while the stop holds and is asked to start after the release; a run a
//!   dead server left interrupted is not touched by the stop or the release.
//!
//! FakeClock and a counting driver only. Written before the change.
#![forbid(unsafe_code)]

#[path = "support/budget.rs"]
mod budget;

#[path = "support/budget_ask.rs"]
mod budget_ask;

use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::{Arc, Mutex};

use am_domain::{Actor, BoxFuture, RunDriver, RunDriverError, RunStartRequest, RunStarted};
use am_engine::scheduler::{LoopParts, ScheduleConfig, ScheduleLoop, StopWatch, release_stop};
use am_store::{CallCaps, Store, WriteCommand};
use am_testkit::FakeClock;
use budget::{Rig, WEEK, breach_of, no_caps, rig};

/// A driver that drives nothing, counts how often it is asked what it
/// drives, and records the workflows it is asked to start.
#[derive(Default)]
struct Counting {
    looked: AtomicU32,
    started: Mutex<Vec<String>>,
}

impl Counting {
    fn looks(&self) -> u32 {
        self.looked.load(Ordering::SeqCst)
    }
}

impl RunDriver for Counting {
    fn start(&self, _: RunStartRequest) -> BoxFuture<Result<RunStarted, RunDriverError>> {
        Box::pin(async { Err(RunDriverError("it starts none".into())) })
    }
    fn start_queued(&self, workflow: String) -> BoxFuture<Result<Option<String>, RunDriverError>> {
        self.started.lock().unwrap().push(workflow);
        Box::pin(async { Ok(None) })
    }
    fn driving(&self) -> Vec<String> {
        self.looked.fetch_add(1, Ordering::SeqCst);
        Vec::new()
    }
    fn cancel_all(&self) {}
}

fn person() -> Actor {
    Actor::Human {
        person: "owner".into(),
        hat: "Owner".into(),
    }
}

/// A loop over `r`'s store whose stop is taken as `owner`; no stop request
/// is ever written, so only the persisted flag can hold it.
fn the_loop(r: &Rig, driver: Arc<Counting>, owner: Actor) -> ScheduleLoop {
    let rt = r.dir.path().join("rt");
    std::fs::create_dir_all(&rt).unwrap();
    let layout = am_domain::RuntimeLayout::at(rt);
    std::fs::write(layout.lock(), b"").unwrap();
    ScheduleLoop::new(LoopParts {
        clock: FakeClock::at("2026-12-14T12:00:00Z"),
        store: Arc::new(Store::open(&r.db).unwrap()),
        driver,
        config: Arc::new(|| ScheduleConfig::Valid(Vec::new())),
        stop: Some(StopWatch {
            layout,
            pid: std::process::id(),
            started_at: "2026-12-14T11:00:00.000Z".into(),
            owner,
        }),
        project: "/project".into(),
    })
}

fn set_stop(r: &Rig) {
    r.store
        .writer()
        .exec(person(), WriteCommand::SetGlobalStop { nonce: None })
        .unwrap();
}

fn release(r: &Rig) {
    let now = "2026-12-14T12:00:00Z".parse().unwrap();
    release_stop(&r.store, person(), now).unwrap();
}

/// A run whose step waits on a Budget ask: the run and the item.
fn waiting(r: &Rig, workflow: &str) -> (String, String) {
    let run = r.run(workflow, "manual", &["work"]);
    let step = r.begin(&run, "work", "seat-a");
    let caps = CallCaps {
        company_week: Some(100),
        ..no_caps()
    };
    let (breach, _) = breach_of(r.reserve(&step, 500, WEEK, caps));
    let item = r.pause_at(&run, &step, breach);
    (run, item)
}

fn status(r: &Rig, run: &str) -> String {
    r.reader().run(run).unwrap().unwrap().status
}

/// The cancels the stop owes are not held in memory alone: a server that
/// starts with the flag set cancels the run that waits for a person, and
/// closes its Inbox item as run cancelled; one begun after that is left.
#[tokio::test]
async fn a_restart_with_the_stop_held_cancels_a_run_that_waits() {
    let r = rig();
    let (run, item) = waiting(&r, "wf");
    set_stop(&r);
    let mut l = the_loop(&r, Arc::default(), person());

    l.tick().await.unwrap();

    assert!(l.held());
    assert_eq!(status(&r, &run), "cancelled");
    assert_eq!(r.item(&item).closed.as_deref(), Some("run_cancelled"));
    let (own, own_item) = waiting(&r, "own");
    l.tick().await.unwrap();
    assert_ne!(status(&r, &own), "cancelled", "begun after the restart");
    assert_eq!(r.item(&own_item).closed, None);
    for entry in r.actions("run.cancelled") {
        assert_eq!(entry["actor"]["kind"], "human");
    }
}

/// A restart with nothing held cancels nothing.
#[tokio::test]
async fn a_restart_without_the_stop_cancels_nothing() {
    let r = rig();
    let (run, item) = waiting(&r, "wf");
    let mut l = the_loop(&r, Arc::default(), person());

    l.tick().await.unwrap();

    assert!(!l.held());
    assert_ne!(status(&r, &run), "cancelled");
    assert_eq!(r.item(&item).closed, None);
}

/// A cancel that cannot be made (the loop's actor is not a person, so the
/// writer refuses it) is tried a few times and then no more.
#[tokio::test]
async fn a_cancel_that_fails_is_tried_a_limited_number_of_times() {
    let r = rig();
    let (run, _) = waiting(&r, "wf");
    set_stop(&r);
    let driver = Arc::new(Counting::default());
    let system = Actor::System {
        component: "scheduler".into(),
    };
    let mut l = the_loop(&r, driver.clone(), system);

    l.tick().await.unwrap();
    assert!(driver.looks() > 0, "it was tried");
    for _ in 0..30 {
        l.tick().await.unwrap();
    }
    let after_thirty = driver.looks();
    for _ in 0..10 {
        l.tick().await.unwrap();
    }

    assert_eq!(driver.looks(), after_thirty, "not tried again every tick");
    assert_ne!(status(&r, &run), "cancelled");
}

/// After a release a cancel the stop still owed is not tried: what waits
/// since is not the stop's.
#[tokio::test]
async fn a_cancel_that_fails_is_not_tried_after_a_release() {
    let r = rig();
    let (run, _) = waiting(&r, "wf");
    set_stop(&r);
    let driver = Arc::new(Counting::default());
    let system = Actor::System {
        component: "scheduler".into(),
    };
    let mut l = the_loop(&r, driver.clone(), system);
    for _ in 0..3 {
        l.tick().await.unwrap();
    }
    assert!(driver.looks() > 3, "tried while the stop held");

    release(&r);
    l.tick().await.unwrap();
    let at_release = driver.looks();
    for _ in 0..5 {
        l.tick().await.unwrap();
    }

    assert!(!l.held());
    // A tick that holds nothing asks once, for the join sweep, and for
    // nothing else: a cancel still owed would ask again.
    assert_eq!(
        driver.looks(),
        at_release + 5,
        "not tried after the release"
    );
    assert_ne!(status(&r, &run), "cancelled");
}

/// What a stop leaves alone, pinned: a queued run that no paused schedule
/// owns and no hand-off made stays queued while the stop holds, is not
/// started by the loop, and is asked to start after the release.
#[tokio::test]
async fn a_queued_run_stays_queued_in_the_stop_and_starts_after_the_release() {
    let r = rig();
    let queued = am_store::new_id();
    r.store
        .writer()
        .exec(
            Actor::System {
                component: "engine".into(),
            },
            WriteCommand::QueueRun {
                run_id: queued.clone(),
                workflow: "wf-q".into(),
                origin: "scheduled".into(),
            },
        )
        .unwrap();
    set_stop(&r);
    let driver = Arc::new(Counting::default());
    let mut l = the_loop(&r, driver.clone(), person());

    for _ in 0..3 {
        l.tick().await.unwrap();
    }
    assert_eq!(status(&r, &queued), "queued");
    assert!(driver.started.lock().unwrap().is_empty(), "held");

    release(&r);
    l.tick().await.unwrap();

    assert_eq!(status(&r, &queued), "queued", "the driver starts it");
    assert_eq!(*driver.started.lock().unwrap(), ["wf-q".to_string()]);
}

/// What a stop leaves alone, pinned: a run a dead server left interrupted
/// (begun, nothing driving it, nothing waiting) is not cancelled by the
/// stop, and the release does not touch it; `agentic resume` is how it
/// goes on.
#[tokio::test]
async fn an_interrupted_run_is_left_as_it_is_by_the_stop_and_the_release() {
    let r = rig();
    let run = r.run("wf-i", "manual", &["work"]);
    r.begin(&run, "work", "seat-a");
    let before = status(&r, &run);
    set_stop(&r);
    let mut l = the_loop(&r, Arc::default(), person());

    for _ in 0..3 {
        l.tick().await.unwrap();
    }
    assert_eq!(status(&r, &run), before);

    release(&r);
    for _ in 0..3 {
        l.tick().await.unwrap();
    }
    assert_eq!(status(&r, &run), before);
    assert_ne!(before, "cancelled");
}
