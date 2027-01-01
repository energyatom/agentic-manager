//! Trust test, RULE-11 (epic org-seats-ui story 6; AD-8, AD-20, AD-28 as
//! amended 2026-12-02; DR-248): what Stop everything will stop, and that it
//! stops it.
//!
//! - `GET /api/v1/stop` (CLI class, a read) says whether the stop holds and
//!   counts what a stop would end: the runs this server drives, their
//!   branches in flight, the runs that wait for a person and the active
//!   schedules; and the schedules a stop left paused.
//! - `POST /api/v1/stop` cancels a run that waits for a person and closes
//!   its Inbox item `run_cancelled`, as `agentic stop` does with no server
//!   (owner, 2026-12-02: "when I stop a run that is waiting at a gate, I
//!   want the run cancelled and its Inbox item marked "run cancelled" so it
//!   can't be approved later").
//!
//! No network beyond 127.0.0.1. Written before the read exists.
#![forbid(unsafe_code)]

#[path = "support/budget.rs"]
mod budget;

#[path = "support/budget_ask.rs"]
mod budget_ask;

#[path = "support/server.rs"]
mod server;

use std::sync::{Arc, Mutex};
use std::time::Duration;

use am_api::{StopDto, StopStateDto};
use am_domain::{Actor, BoxFuture, RunDriver, RunDriverError, RunStartRequest, RunStarted};
use am_engine::scheduler::{LoopParts, ScheduleConfig, ScheduleLoop, StopWatch};
use am_server::{AppState, FixtureRoute, bind, router_with_fixture, serve_router};
use am_store::{CallCaps, WriteCommand, new_id};
use am_testkit::FakeClock;
use budget::{Rig, WEEK, breach_of, no_caps, rig};
use server::{TOKEN_HEADER, raw, req};

const STOP: &str = "/api/v1/stop";

struct Served {
    port: u16,
    token: String,
}

/// A driver that drives the runs it is told to, and starts none.
#[derive(Default)]
struct Drives(Mutex<Vec<String>>);

impl RunDriver for Drives {
    fn start(&self, _: RunStartRequest) -> BoxFuture<Result<RunStarted, RunDriverError>> {
        Box::pin(async { Err(RunDriverError("it starts none".into())) })
    }
    fn start_queued(&self, _: String) -> BoxFuture<Result<Option<String>, RunDriverError>> {
        Box::pin(async { Ok(None) })
    }
    fn driving(&self) -> Vec<String> {
        self.0.lock().unwrap().clone()
    }
    fn cancel_all(&self) {}
}

async fn serve(r: &Rig) -> Served {
    serve_with(r, Arc::default()).await
}

async fn serve_with(r: &Rig, driver: Arc<Drives>) -> Served {
    let (listener, port) = bind(0).await.unwrap();
    let state = AppState::builder(port)
        .project_db(r.db.clone())
        .project_writer(r.store.writer())
        .run_driver(driver)
        .build();
    let router = router_with_fixture(state.clone(), FixtureRoute::new());
    tokio::spawn(async move {
        let _ = serve_router(listener, router, std::future::pending()).await;
    });
    Served {
        port,
        token: state.cli_token().expose().to_string(),
    }
}

impl Served {
    async fn ask(&self, method: &str, path: &str) -> server::Resp {
        let h = vec![
            ("Host", format!("127.0.0.1:{}", self.port)),
            (TOKEN_HEADER, self.token.clone()),
        ];
        raw(self.port, req(method, path, &h, "{}")).await
    }

    async fn state(&self) -> StopStateDto {
        let r = self.ask("GET", STOP).await;
        assert_eq!(r.status, 200, "{}", r.text());
        serde_json::from_str(&r.body).unwrap()
    }
}

/// A run whose step waits on a Budget ask: the run, its step and the item.
fn waiting(r: &Rig) -> (String, String, String) {
    waiting_in(r, "wf")
}

fn waiting_in(r: &Rig, workflow: &str) -> (String, String, String) {
    let run = r.run(workflow, "manual", &["work"]);
    let step = r.begin(&run, "work", "seat-a");
    let caps = CallCaps {
        company_week: Some(100),
        ..no_caps()
    };
    let (breach, _) = breach_of(r.reserve(&step, 500, WEEK, caps));
    let item = r.pause_at(&run, &step, breach);
    (run, step, item)
}

fn active_schedule(r: &Rig) -> String {
    let id = new_id();
    r.store
        .writer()
        .exec(
            Actor::System {
                component: "scheduler".into(),
            },
            WriteCommand::SyncTrigger {
                trigger_id: id.clone(),
                workflow: "wf".into(),
                index: 0,
                cron: "0 8 * * 2".into(),
                tz: "UTC".into(),
                catch_up: "once".into(),
                next_fire: Some("2026-11-24T08:00:00Z".into()),
            },
        )
        .unwrap();
    r.store
        .writer()
        .exec(
            Actor::Human {
                person: "owner".into(),
                hat: "Owner".into(),
            },
            WriteCommand::ResumeTrigger {
                trigger_id: id.clone(),
                next_fire: "2026-11-24T08:00:00Z".into(),
            },
        )
        .unwrap();
    id
}

#[tokio::test]
async fn the_read_counts_what_a_stop_would_end_and_changes_nothing() {
    let r = rig();
    let (run, _, _) = waiting(&r);
    active_schedule(&r);
    // One waits; one that ran to its end does not.
    r.spent_run("done", "seat-a", 10, WEEK);
    let s = serve(&r).await;
    let before = r.audit().len();

    let got = s.state().await;

    assert_eq!(
        got,
        StopStateDto {
            held: false,
            held_until_restart: false,
            queued_cancel_owed: false,
            running_workflows: 0,
            branches_in_flight: 0,
            approved_calls: 0,
            queued_runs: 0,
            waiting_runs: 1,
            interrupted_runs: 0,
            active_schedules: 1,
            stopped_schedules: 0,
        }
    );
    assert_eq!(r.audit().len(), before, "a read writes nothing");
    let row = r.reader().run(&run).unwrap().unwrap();
    assert_ne!(row.status, "cancelled");
}

/// Review round 2: the pause of a schedule cancels its queued runs, so the
/// read counts them, and exactly those are cancelled.
#[tokio::test]
async fn the_queued_runs_of_the_schedules_it_pauses_are_counted() {
    let r = rig();
    let schedule = active_schedule(&r);
    let at = |day: u32| am_store::CatchUpRun {
        run_id: new_id(),
        scheduled_for: format!("2026-11-{day}T08:00:00.000Z"),
    };
    let (first, queued) = (at(22), at(23));
    r.exec(WriteCommand::RecordCatchUp {
        trigger_id: schedule,
        first,
        queued: vec![queued.clone()],
        dropped: None,
        missed: am_store::MissedFires {
            count: 2,
            at_least: false,
            first: "2026-11-22T08:00:00.000Z".into(),
            last: "2026-11-23T08:00:00.000Z".into(),
        },
        next_fire: "2026-11-24T08:00:00.000Z".into(),
    })
    .unwrap();
    let s = serve(&r).await;
    let before = s.state().await;
    assert_eq!((before.queued_runs, before.approved_calls), (1, 0));

    assert_eq!(s.ask("POST", STOP).await.status, 200);

    let run = r.reader().run(&queued.run_id).unwrap().unwrap();
    assert_eq!(run.status, "cancelled");
    assert_eq!(s.state().await.queued_runs, 0);
}

/// The engine leaves a run that begins to wait just as the stop lands
/// waiting; the server cancels it once it is no longer driven. A run that
/// begins to wait after the stop (a person's own start) is not touched.
#[tokio::test]
async fn a_run_that_began_to_wait_as_the_stop_landed_is_cancelled_once_it_is_let_go() {
    let r = rig();
    let (run, _, item) = waiting(&r);
    let driver = Arc::new(Drives(Mutex::new(vec![run.clone()])));
    let s = serve_with(&r, driver.clone()).await;
    let status = |id: &str| r.reader().run(id).unwrap().unwrap().status;

    let answer = s.ask("POST", STOP).await;

    let said: StopDto = serde_json::from_str(&answer.body).unwrap();
    assert_eq!((said.stopped_runs, said.waiting_runs), (1, 0));
    tokio::time::sleep(Duration::from_millis(250)).await;
    assert_ne!(status(&run), "cancelled", "the engine's while it drives it");

    let (later, _, _) = waiting_in(&r, "later");
    driver.0.lock().unwrap().clear();
    for _ in 0..50 {
        if status(&run) == "cancelled" {
            break;
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    assert_eq!(status(&run), "cancelled");
    assert_eq!(r.item(&item).closed.as_deref(), Some("run_cancelled"));
    assert_ne!(status(&later), "cancelled");
}

/// Review round 1: `agentic stop` against this server is the same stop
/// (EXPERIENCE, Stop everything: "Same effect as `agentic stop`"): the loop
/// that takes its request cancels the waiting run too, and one that begins
/// to wait as the stop lands once it is let go.
#[tokio::test]
async fn agentic_stop_against_the_server_cancels_the_waiting_runs_too() {
    const STARTED: &str = "2026-12-14T11:00:00.000Z";
    let r = rig();
    let (run, _, item) = waiting(&r);
    let (late, _, late_item) = waiting_in(&r, "late");
    let driver = Arc::new(Drives(Mutex::new(vec![late.clone()])));
    let rt = r.dir.path().join("rt");
    std::fs::create_dir_all(&rt).unwrap();
    let layout = am_domain::RuntimeLayout::at(rt);
    std::fs::write(layout.lock(), b"").unwrap();
    let mut l = ScheduleLoop::new(LoopParts {
        clock: FakeClock::at("2026-12-14T12:00:00Z"),
        store: Arc::new(am_store::Store::open(&r.db).unwrap()),
        driver: driver.clone(),
        config: Arc::new(|| ScheduleConfig::Valid(Vec::new())),
        stop: Some(StopWatch {
            layout: layout.clone(),
            pid: std::process::id(),
            started_at: STARTED.into(),
            owner: Actor::Human {
                person: "owner".into(),
                hat: "Owner".into(),
            },
        }),
        project: "/project".into(),
    });
    am_store::write_stop_request(
        &layout,
        &am_store::StopRequest {
            pid: std::process::id(),
            started_at: STARTED.into(),
            runs: vec![],
            nonce: "nonce-1".into(),
        },
    )
    .unwrap();
    let status = |id: &str| r.reader().run(id).unwrap().unwrap().status;

    l.tick().await.unwrap();

    assert!(l.held());
    assert_eq!(status(&run), "cancelled");
    assert_eq!(r.item(&item).closed.as_deref(), Some("run_cancelled"));
    assert_ne!(
        status(&late),
        "cancelled",
        "the engine's while it drives it"
    );

    let (later, _, _) = waiting_in(&r, "later");
    driver.0.lock().unwrap().clear();
    l.tick().await.unwrap();
    assert_eq!(status(&late), "cancelled");
    assert_eq!(r.item(&late_item).closed.as_deref(), Some("run_cancelled"));
    assert_ne!(status(&later), "cancelled", "begun after the stop");
    for entry in r.actions("run.cancelled") {
        assert_eq!(entry["actor"]["kind"], "human");
    }
}

#[tokio::test]
async fn a_stop_cancels_a_run_that_waits_for_a_person_and_closes_its_item() {
    let r = rig();
    let (run, step, item) = waiting(&r);
    let schedule = active_schedule(&r);
    let s = serve(&r).await;

    let answer = s.ask("POST", STOP).await;

    assert_eq!(answer.status, 200, "{}", answer.text());
    let said: StopDto = serde_json::from_str(&answer.body).unwrap();
    assert!(said.held);
    assert_eq!((said.waiting_runs, said.paused_schedules), (1, 1));
    assert!(said.words.contains("1 waiting run"), "{}", said.words);
    assert_eq!(r.reader().run(&run).unwrap().unwrap().status, "cancelled");
    assert_eq!(r.status_of_step(&run, &step), "cancelled");
    assert_eq!(r.item(&item).closed.as_deref(), Some("run_cancelled"));
    assert!(r.raise(&item, 1_000).is_err(), "it is never answered later");
    let cancelled = r.actions("run.cancelled");
    assert_eq!(cancelled.len(), 1);
    assert_eq!(cancelled[0]["actor"]["kind"], "human");

    assert_eq!(
        s.state().await,
        StopStateDto {
            held: true,
            held_until_restart: false,
            queued_cancel_owed: false,
            running_workflows: 0,
            branches_in_flight: 0,
            approved_calls: 0,
            queued_runs: 0,
            waiting_runs: 0,
            interrupted_runs: 0,
            active_schedules: 0,
            stopped_schedules: 1,
        }
    );
    assert_eq!(
        r.reader().trigger(&schedule).unwrap().unwrap().state,
        "paused:stop"
    );
}
