//! Story 12.26 trust test (AD-18, AD-39, AD-20, AD-9; DR-529): a Source's
//! schedule starts its loads, on the workflows' own scheduler loop. It
//! arrives paused; Stop everything, the owner's pause and a budget breach
//! hold it, also while a load gets ready; a fire past the daily limit is
//! skipped with its reason and sends no request; missed fires start at most
//! one load.
//!
//! The loop reads the project's own files, on a FakeClock; the loads go
//! through am-net's real client over the scripted transport. No network, no
//! model. No paid connector ships yet, so the breach is a fixture
//! connector's. Written before a Source's schedule started anything.
#![forbid(unsafe_code)]
#![cfg(unix)]

#[path = "support/egress.rs"]
mod egress;

#[path = "support/extract.rs"]
mod extract;

#[path = "support/drop.rs"]
mod drop_rig;

#[path = "support/web.rs"]
mod web;

use std::path::Path;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use am_app::runtime::Opened;
use am_app::schedule_driver::ScheduleDriver;
use am_app::web_sources::{ProjectSources, paid_service};
use am_domain::{
    Actor, BoxFuture, CleanupPolicy, Fire, LoadLimits, PageConnector, PageRead, PageRows,
    RunDriver, RunDriverError, RunStartRequest, RunStarted, SourceSpec, StartSkipped,
};
use am_engine::scheduler::{LoopParts, ScheduleEntry, ScheduleLoop, list};
use am_engine::sources::{LoadStart, StopMark};
use am_engine::web_load::{PaidService, TableTarget, begin_load, finish_load};
use am_server::SourceDesk;
use am_store::{NoticeRow, Reader, Store, WriteCommand};
use am_testkit::FakeClock;
use drop_rig::Env;
use rusqlite::Connection;
use web::*;

/// A Monday, and the Tuesdays at 08:00 UTC after it.
const MONDAY: &str = "2026-12-14T12:00:00Z";
const FIRST: &str = "2026-12-15T08:00:01Z";
const SECOND: &str = "2026-12-22T08:00:01Z";
const THIRD: &str = "2026-12-29T08:00:01Z";
const FOURTH: &str = "2027-01-05T08:00:01Z";

/// The fire of [`FIRST`].
fn first_fire() -> Fire {
    Fire {
        scheduled_for: "2026-12-15T08:00:00.000Z".into(),
        day_from: "2026-12-14T08:00:01.000Z".into(),
    }
}

fn first_schedule() -> LoadStart {
    LoadStart::by_schedule(false, first_fire())
}

fn owner() -> Actor {
    Actor::Human {
        person: "owner".into(),
        hat: "Owner".into(),
    }
}

/// The driver of a project with no workflow to start.
struct NoRuns;

impl RunDriver for NoRuns {
    fn start(&self, request: RunStartRequest) -> BoxFuture<Result<RunStarted, RunDriverError>> {
        panic!("a Source's fire went to the workflows: {request:?}")
    }
    fn start_queued(&self, workflow: String) -> BoxFuture<Result<Option<String>, RunDriverError>> {
        panic!("a run of {workflow} was queued")
    }
    fn driving(&self) -> Vec<String> {
        Vec::new()
    }
    fn cancel_all(&self) {}
}

/// A project whose Sources' schedules are run by the loop.
struct Rig {
    opened: Opened,
    clock: Arc<FakeClock>,
    desk: ProjectSources,
    driver: Arc<dyn RunDriver>,
    ticks: ScheduleLoop,
}

fn schedule_loop(
    env: &Env,
    store: Arc<Store>,
    clock: &Arc<FakeClock>,
    driver: Arc<dyn RunDriver>,
) -> ScheduleLoop {
    ScheduleLoop::new(LoopParts {
        clock: clock.clone(),
        store,
        driver,
        config: am_app::schedules::config_source(env.root.clone()),
        stop: None,
        project: env.root.clone(),
    })
}

impl Rig {
    fn of(env: &Env, egress: am_app::cli::RunEgress) -> Rig {
        let opened = env.open();
        let store = Arc::new(opened.store.handle());
        let mut desk =
            ProjectSources::new(env.places.clone(), env.root.clone(), store.clone(), egress);
        desk.parser = Some(Ok(drop_rig::isolated(&env.helper)));
        let driver: Arc<dyn RunDriver> =
            Arc::new(ScheduleDriver::new(Arc::new(NoRuns), desk.clone()));
        let clock = FakeClock::at(MONDAY);
        let ticks = schedule_loop(env, store, &clock, driver.clone());
        Rig {
            opened,
            clock,
            desk,
            driver,
            ticks,
        }
    }

    fn web(w: &Web) -> Rig {
        Rig::of(&w.env, egress_over(&w.transport))
    }

    async fn tick_at(&mut self, at: &str) {
        self.clock.set(at);
        self.ticks.tick().await.unwrap();
    }

    fn reader(&self) -> Reader {
        self.opened.store.reader().unwrap()
    }

    /// The one schedule of the project.
    fn entry(&self) -> ScheduleEntry {
        let mut all = list(&self.reader()).unwrap();
        assert_eq!(all.len(), 1, "{all:#?}");
        all.remove(0)
    }

    /// A person resumes the schedule, now.
    fn resume(&self) {
        let now = am_domain::Clock::now(&*self.clock);
        let id = self.entry().id;
        am_engine::scheduler::resume_trigger(&self.opened.store, owner(), &id, now).unwrap();
    }

    fn pause(&self) {
        let id = self.entry().id;
        am_engine::scheduler::pause_trigger(&self.opened.store, owner(), &id).unwrap();
    }

    fn exec(&self, command: WriteCommand) {
        self.opened.store.writer().exec(owner(), command).unwrap();
    }

    /// The loads of `source`, oldest first, as (origin, status), once none
    /// runs.
    async fn loads(&self, source: &str) -> Vec<(String, String)> {
        for _ in 0..600 {
            if self.reader().running_loads().unwrap() == 0 {
                let db = self.opened.layout.state_db();
                return origins(&db, source);
            }
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
        panic!("a load of {source} did not end");
    }

    /// The reasons of the skipped fires, in order.
    fn skips(&self) -> Vec<String> {
        self.reader()
            .audit_args("trigger.skipped", &self.entry().id)
            .unwrap()
            .into_iter()
            .map(|a| a["reason"].clone())
            .collect()
    }

    fn notices(&self) -> Vec<NoticeRow> {
        let mut open = self.reader().open_notices().unwrap();
        open.retain(|n| n.kind == am_store::NOTICE_FIRE_SKIPPED);
        open
    }
}

fn origins(db: &Path, source: &str) -> Vec<(String, String)> {
    let c = Connection::open(db).unwrap();
    let mut st = c
        .prepare("SELECT origin, status FROM runs WHERE workflow = ?1 ORDER BY created_at, rowid")
        .unwrap();
    st.query_map([format!("source:{source}")], |r| Ok((r.get(0)?, r.get(1)?)))
        .unwrap()
        .collect::<Result<_, _>>()
        .unwrap()
}

fn loaded(origin: &str) -> (String, String) {
    (origin.into(), "succeeded".into())
}

/// Appends `lines` to a Source's file; the owner confirms it.
fn append(env: &Env, source: &str, lines: &str) {
    let path = env.root.join(format!("sources/{source}.yaml"));
    let text = std::fs::read_to_string(&path).unwrap();
    std::fs::write(&path, format!("{text}{lines}")).unwrap();
    env.owner_confirms_files();
}

fn tuesdays(catch_up: &str) -> String {
    format!("trigger:\n  schedule:\n    cron: \"0 8 * * 2\"\n    catch_up: {catch_up}\n")
}

/// The web project with a two-page Source `timed`, on Tuesdays at 08:00.
fn timed(limits: &str, catch_up: &str) -> Web {
    let w = Web::new();
    w.add_source("timed", 2, limits);
    append(&w.env, "timed", &tuesdays(catch_up));
    w
}

/// A rig over `w`, its schedule arrived and resumed on Monday.
async fn resumed(w: &Web) -> Rig {
    let mut rig = Rig::web(w);
    rig.tick_at(MONDAY).await;
    rig.resume();
    rig
}

#[tokio::test]
async fn a_sources_schedule_starts_a_load() {
    let w = timed("", "once");
    let mut rig = Rig::web(&w);
    rig.tick_at(MONDAY).await;
    let arrived = rig.entry();
    assert_eq!(arrived.workflow, "source:timed");
    assert_eq!(arrived.state, "paused:owner", "a person starts it");
    rig.tick_at(FIRST).await;
    assert!(rig.loads("timed").await.is_empty());

    rig.resume();
    rig.tick_at(SECOND).await;
    assert_eq!(rig.loads("timed").await, [loaded("scheduled")]);
    assert_eq!(w.pages_requested(), [numbered(1), numbered(2)]);
    assert_eq!(w.rows("pages", "address").len(), 2);
    let fired = rig.entry();
    assert_eq!(
        fired.last_fired.as_deref(),
        Some("2026-12-22T08:00:00.000Z")
    );
    assert_eq!(fired.next_fire.as_deref(), Some("2026-12-29T08:00:00.000Z"));
    // One fire, one load.
    rig.tick_at("2026-12-22T08:00:02Z").await;
    assert_eq!(rig.loads("timed").await.len(), 1);
    rig.desk.close().await;
}

#[tokio::test]
async fn an_owners_pause_holds_it_until_a_person_resumes() {
    let w = timed("", "all");
    let mut rig = resumed(&w).await;
    rig.pause();
    rig.tick_at(SECOND).await;
    assert!(rig.loads("timed").await.is_empty());
    assert!(w.requested().is_empty(), "{:?}", w.requested());

    // The paused time is never caught up.
    rig.resume();
    rig.tick_at("2026-12-22T09:00:00Z").await;
    assert!(rig.loads("timed").await.is_empty());
    rig.tick_at(THIRD).await;
    assert_eq!(rig.loads("timed").await, [loaded("scheduled")]);
    rig.desk.close().await;
}

#[tokio::test]
async fn stop_everything_holds_it_until_a_person_resumes() {
    let w = timed("", "once");
    let mut rig = resumed(&w).await;
    rig.exec(WriteCommand::SetGlobalStop { nonce: None });
    assert_eq!(rig.entry().state, "paused:stop");
    rig.tick_at(FIRST).await;
    // Resumed while the stop holds: still nothing.
    rig.resume();
    rig.tick_at(SECOND).await;
    assert_eq!(rig.skips(), ["stopped"]);
    let now = SECOND.parse().unwrap();
    am_engine::scheduler::release_stop(&rig.opened.store, owner(), now).unwrap();
    rig.tick_at("2026-12-22T09:00:00Z").await;
    assert!(rig.loads("timed").await.is_empty());
    assert!(w.requested().is_empty(), "{:?}", w.requested());

    rig.tick_at(THIRD).await;
    assert_eq!(rig.loads("timed").await, [loaded("scheduled")]);
    rig.desk.close().await;
}

/// The checks before a load take a while; what lands meanwhile holds it.
#[tokio::test]
async fn a_pause_or_a_stop_while_a_load_gets_ready_sends_nothing() {
    let w = timed("", "once");
    let rig = resumed(&w).await;
    let request = || RunStartRequest::Scheduled {
        workflow: "source:timed".into(),
        trigger_id: rig.entry().id,
        fire: first_fire(),
    };
    // Polled once: it waits in its checks, which run on another thread.
    let mut asked = rig.driver.start(request());
    tokio::select! {
        biased;
        _ = &mut asked => panic!("it was answered before its checks ended"),
        () = std::future::ready(()) => {}
    }
    rig.pause();
    match asked.await.unwrap() {
        RunStarted::Skipped {
            reason: StartSkipped::NotActive,
            ..
        } => {}
        other => panic!("{other:?}"),
    }

    rig.resume();
    let mut asked = rig.driver.start(request());
    tokio::select! {
        biased;
        _ = &mut asked => panic!("it was answered before its checks ended"),
        () = std::future::ready(()) => {}
    }
    rig.exec(WriteCommand::SetGlobalStop { nonce: None });
    assert!(asked.await.unwrap_err().is_stopped());
    assert!(rig.driver.start(request()).await.unwrap_err().is_stopped());
    assert!(rig.loads("timed").await.is_empty());
    assert!(w.requested().is_empty(), "{:?}", w.requested());
    rig.desk.close().await;
}

#[tokio::test]
async fn a_fire_past_the_daily_limit_is_skipped_with_its_reason() {
    let w = timed("  max_loads_per_day: 1\n", "once");
    let mut rig = resumed(&w).await;
    rig.desk.load("timed".into()).await.unwrap().unwrap();
    assert_eq!(rig.loads("timed").await, [loaded("manual")]);
    let before = w.requested().len();

    rig.tick_at(FIRST).await;
    // Then two missed while the Mac slept.
    rig.tick_at("2026-12-30T12:00:00Z").await;
    assert_eq!(rig.skips(), ["daily_limit", "daily_limit"]);
    assert_eq!(rig.loads("timed").await.len(), 1);
    assert_eq!(
        w.requested().len(),
        before,
        "no request, robots.txt included"
    );
    let entry = rig.entry();
    assert_eq!(entry.state, "active");
    assert_eq!(entry.next_fire.as_deref(), Some("2027-01-05T08:00:00.000Z"));
    let said = rig.notices();
    assert_eq!(said.len(), 2, "{said:#?}");
    for n in &said {
        assert!(n.title.contains("Source `timed`"), "{}", n.title);
        assert!(n.body.contains("`max_loads_per_day`"), "{}", n.body);
    }
    rig.desk.close().await;
}

/// A Source `timed` with one load a day, on `cron` in Berlin, resumed on
/// 27 March 2026. Summer time starts there on 29 March.
async fn one_a_day(cron: &str) -> (Web, Rig) {
    let w = Web::new();
    w.add_source("timed", 1, "  max_loads_per_day: 1\n");
    let lines = format!(
        "trigger:\n  schedule:\n    cron: \"{cron}\"\n    timezone: Europe/Berlin\n    catch_up: once\n"
    );
    append(&w.env, "timed", &lines);
    let mut rig = Rig::web(&w);
    rig.tick_at("2026-03-27T12:00:00Z").await;
    rig.resume();
    (w, rig)
}

/// The day is counted from fire to fire, on the loop's clock: yesterday's
/// load does not hold today's, also when it fired late, and on a day of 23
/// hours.
#[tokio::test]
async fn a_daily_schedule_with_one_load_a_day_loads_every_day() {
    let (_w, mut rig) = one_a_day("0 8 * * *").await;
    let mut expected = Vec::new();
    for at in [
        "2026-03-28T07:00:40Z",
        "2026-03-29T06:00:00Z",
        "2026-03-30T06:00:01Z",
        "2026-03-31T06:00:00Z",
    ] {
        rig.tick_at(at).await;
        expected.push(loaded("scheduled"));
        assert_eq!(rig.loads("timed").await, expected, "{at}");
    }
    // Two were missed; the load on wake counts for the fire it makes up for.
    rig.tick_at("2026-04-02T18:00:00Z").await;
    expected.push(loaded("catch-up"));
    assert_eq!(rig.loads("timed").await, expected);
    rig.tick_at("2026-04-03T06:00:00Z").await;
    expected.push(loaded("scheduled"));
    assert_eq!(rig.loads("timed").await, expected);
    assert!(rig.skips().is_empty(), "{:?}", rig.skips());
    rig.desk.close().await;
}

/// A second fire within the day is past the limit.
#[tokio::test]
async fn a_schedule_never_loads_more_often_a_day_than_its_limit() {
    let (_w, mut rig) = one_a_day("0 8,20 * * *").await;
    for at in [
        "2026-03-27T19:00:00Z",
        "2026-03-28T07:00:00Z",
        "2026-03-28T19:00:00Z",
        "2026-03-29T06:00:00Z",
    ] {
        rig.tick_at(at).await;
        // It ends before the next fire.
        rig.loads("timed").await;
    }
    assert_eq!(rig.loads("timed").await, vec![loaded("scheduled"); 2]);
    assert_eq!(rig.skips(), ["daily_limit"; 2]);
    rig.desk.close().await;
}

/// `agentic stop` whose flag cannot be written: the driver's own stop ends
/// a load that runs, with no word of it in the store.
#[tokio::test]
async fn the_drivers_stop_ends_a_running_load() {
    let w = Web::new();
    // One second passes between two pages.
    w.add_source("long", 8, "");
    w.add_source("later", 1, "");
    let rig = Rig::web(&w);
    let run = rig.desk.load("long".into()).await.unwrap().unwrap();
    for _ in 0..500 {
        if !w.pages_requested().is_empty() {
            break;
        }
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    rig.driver.cancel_all();
    rig.loads("long").await;
    let asked = w.pages_requested().len();
    assert!((1..8).contains(&asked), "{asked} pages were asked for");
    assert!(rig.reader().global_stop().unwrap().is_none());
    assert!(!rig.reader().load_runs("long").unwrap().is_empty(), "{run}");

    // It ends what ran then, not what a person starts after it.
    rig.desk.load("later".into()).await.unwrap().unwrap();
    assert_eq!(rig.loads("later").await, [loaded("manual")]);
    rig.desk.close().await;
}

#[tokio::test]
async fn fires_missed_while_asleep_start_at_most_one_load() {
    for (catch_up, runs, words) in [
        ("once", 1, "run once on wake"),
        ("all", 1, "run once on wake"),
        ("skip", 0, "skip what was missed"),
    ] {
        let w = timed("", catch_up);
        let mut rig = resumed(&w).await;
        assert!(rig.entry().words.contains(words), "{}", rig.entry().words);
        // Three Tuesdays went by.
        rig.tick_at("2026-12-30T12:00:00Z").await;
        rig.tick_at("2026-12-30T12:00:01Z").await;
        assert_eq!(
            rig.loads("timed").await,
            vec![loaded("catch-up"); runs],
            "{catch_up}"
        );
        assert_eq!(w.pages_requested().len(), 2 * runs, "{catch_up}");
        let said = rig.notices();
        assert_eq!(said.len(), 1, "{said:#?}");
        assert!(said[0].title.contains("Source `timed`"), "{said:#?}");
        let counted = if runs == 1 {
            "3 missed; ran the newest 1; skipped 2"
        } else {
            "3 missed; ran none; skipped 3"
        };
        assert!(said[0].body.contains(counted), "{}", said[0].body);
        rig.tick_at(FOURTH).await;
        let last = rig.loads("timed").await.pop();
        assert_eq!(last, Some(loaded("scheduled")), "{catch_up}");
        rig.desk.close().await;
    }
}

#[tokio::test]
async fn removing_the_schedule_from_the_file_ends_it() {
    let w = timed("", "once");
    let mut rig = resumed(&w).await;
    let path = w.env.root.join("sources/timed.yaml");
    let text = std::fs::read_to_string(&path).unwrap();
    let without = text.replace(&tuesdays("once"), "");
    assert_ne!(without, text);
    std::fs::write(&path, without).unwrap();
    rig.tick_at(FIRST).await;
    rig.tick_at(SECOND).await;
    assert!(list(&rig.reader()).unwrap().is_empty());
    assert!(rig.loads("timed").await.is_empty());
    assert!(w.requested().is_empty(), "{:?}", w.requested());
}

#[tokio::test]
async fn a_fire_while_a_load_runs_is_skipped() {
    let w = timed("", "once");
    let mut rig = resumed(&w).await;
    let store = &rig.opened.store;
    let spec = SourceSpec {
        id: "timed".into(),
        ..paid_spec()
    };
    let _running = begin_load(store, owner(), &spec, StopMark::now(store).unwrap()).unwrap();
    rig.tick_at(FIRST).await;
    assert_eq!(rig.skips(), ["unfinished_run"]);
    assert!(w.requested().is_empty(), "{:?}", w.requested());
    let said = rig.notices();
    assert_eq!(said.len(), 1, "{said:#?}");
    assert!(said[0].title.contains("Source `timed`"), "{said:#?}");
}

#[tokio::test]
async fn a_drop_folders_schedule_loads_its_files_and_what_cannot_load_says_so() {
    let env = Env::confirmed();
    append(&env, "drops", &tuesdays("once"));
    env.put("drops", "notes.txt", b"plain notes\n");
    let mut rig = Rig::of(&env, drop_rig::no_network());
    rig.tick_at(MONDAY).await;
    rig.resume();
    rig.tick_at(FIRST).await;
    assert_eq!(rig.loads("drops").await, [loaded("scheduled")]);
    assert_eq!(env.records("drops").len(), 1);
    assert!(env.names(&env.drop_dir("drops")).is_empty(), "archived");
    rig.desk.close().await;
    drop(rig);

    // A drop folder's table output comes with a later story.
    let env = Env::confirmed();
    append(&env, "tabled", &tuesdays("once"));
    let mut rig = Rig::of(&env, drop_rig::no_network());
    rig.tick_at(MONDAY).await;
    rig.resume();
    rig.tick_at(FIRST).await;
    rig.tick_at(SECOND).await;
    assert_eq!(rig.skips(), ["not_started", "not_started"]);
    assert!(rig.loads("tabled").await.is_empty());
    assert_eq!(rig.notices().len(), 1, "one while it is open");
}

/// Only the scheduler's own actor starts a load as a schedule's.
#[tokio::test]
async fn a_person_or_another_part_of_the_app_starts_no_scheduled_load() {
    let w = timed("", "once");
    let rig = resumed(&w).await;
    for (by, origin) in [
        (owner(), "scheduled"),
        (owner(), "catch-up"),
        (
            Actor::System {
                component: "drop-watch".into(),
            },
            "scheduled",
        ),
    ] {
        let begin = am_store::LoadCommand::Begin {
            run_id: am_store::new_id(),
            step_run_id: am_store::new_id(),
            source_id: "timed".into(),
            origin: origin.into(),
        };
        let writer = rig.opened.store.writer();
        let refused = writer.exec(by.clone(), WriteCommand::Load(begin));
        assert!(refused.is_err(), "{by:?} {origin}");
        let begin = am_store::LoadCommand::BeginScheduled {
            run_id: am_store::new_id(),
            step_run_id: am_store::new_id(),
            source_id: "timed".into(),
            catch_up: origin == "catch-up",
            scheduled_for: first_fire().scheduled_for,
        };
        let refused = writer.exec(by.clone(), WriteCommand::Load(begin));
        assert!(refused.is_err(), "{by:?} {origin}");
    }
}

// ------------------------------------------------------------- a paid Source

fn paid_spec() -> SourceSpec {
    SourceSpec {
        id: "paid".into(),
        connector: "http-reader".into(),
        owner_seat: "keeper".into(),
        cleanup: CleanupPolicy::Keep,
        table_output: true,
        limits: LoadLimits::default(),
    }
}

/// A crawl service that reads each of three pages for one credit.
struct Service {
    asked: Arc<AtomicUsize>,
}

impl PageConnector for Service {
    fn kind(&self) -> &'static str {
        "http-reader"
    }
    fn pages(&self) -> Vec<String> {
        (1..=3).map(numbered).collect()
    }
    fn most_units(&self, _url: &str) -> Option<u64> {
        Some(1)
    }
    fn read(&self, url: String, _max_bytes: u64) -> BoxFuture<PageRead> {
        self.asked.fetch_add(1, Ordering::SeqCst);
        Box::pin(async move {
            PageRead {
                bytes: 1,
                rows: Ok(PageRows {
                    url,
                    sha256: "c".repeat(64),
                    rows: Vec::new(),
                    rejected: Vec::new(),
                }),
                used: None,
            }
        })
    }
}

/// Starts the paid Source's loads as the app's driver starts a load.
struct PaidLoads {
    store: Arc<Store>,
    paid: PaidService,
    asked: Arc<AtomicUsize>,
    asks: Mutex<Vec<String>>,
}

impl RunDriver for PaidLoads {
    fn start(&self, request: RunStartRequest) -> BoxFuture<Result<RunStarted, RunDriverError>> {
        assert!(
            matches!(&request, RunStartRequest::Scheduled { workflow, .. } if workflow == "source:paid"),
            "{request:?}"
        );
        let (store, paid) = (self.store.clone(), self.paid.clone());
        let service = Arc::new(Service {
            asked: self.asked.clone(),
        });
        self.asks.lock().unwrap().push("start".into());
        Box::pin(async move {
            let mark = StopMark::now(&store).unwrap();
            let begun = begin_load(&store, first_schedule(), &paid_spec(), mark).unwrap();
            let run_id = begun.run_id.clone();
            let target = TableTarget {
                table_id: "pages".into(),
                key: "address".into(),
                columns: vec!["address".into(), "title".into()],
            };
            finish_load(&store, begun, &paid_spec(), service, &target, Some(&paid))
                .await
                .unwrap();
            Ok(RunStarted::Started { run_id })
        })
    }
    fn start_queued(&self, workflow: String) -> BoxFuture<Result<Option<String>, RunDriverError>> {
        panic!("a run of {workflow} was queued")
    }
    fn driving(&self) -> Vec<String> {
        Vec::new()
    }
    fn cancel_all(&self) {}
}

/// `max_spend_per_load` covers two of the Source's three pages.
#[tokio::test]
async fn a_budget_breach_pauses_the_sources_schedule() {
    let w = Web::new();
    w.add_source("paid", 3, "  max_spend_per_load: 0.02\n");
    std::fs::create_dir_all(w.env.root.join("models")).unwrap();
    std::fs::write(
        w.env.root.join("models/prices.yaml"),
        "schema_version: 2\nupdated: 2026-12-01\nrates:\n  - currency: EUR\n    per_usd: 1.0\nservices:\n  - id: crawly\n    unit: credit\n    usd_per_unit: 0.01\n",
    )
    .unwrap();
    let accounts = w.env.places.user.accounts_file();
    std::fs::create_dir_all(accounts.parent().unwrap()).unwrap();
    let listed = std::fs::read(am_testkit::fixture("accounts/sources.yaml")).unwrap();
    std::fs::write(accounts, listed).unwrap();
    let lines = format!("account: crawly\n{}", tuesdays("all"));
    append(&w.env, "paid", &lines);

    let opened = w.env.open();
    let store = Arc::new(opened.store.handle());
    let snapshot = am_config::load(&w.env.root).unwrap().snapshot.unwrap();
    let paid = paid_service(&w.env.places, &snapshot, &snapshot.sources()["paid"])
        .unwrap()
        .unwrap();
    let asked = Arc::new(AtomicUsize::new(0));
    let driver = Arc::new(PaidLoads {
        store: store.clone(),
        paid,
        asked: asked.clone(),
        asks: Mutex::new(Vec::new()),
    });
    let clock = FakeClock::at(MONDAY);
    let mut ticks = schedule_loop(&w.env, store.clone(), &clock, driver.clone());
    ticks.tick().await.unwrap();
    let entry = || list(&store.reader().unwrap()).unwrap().remove(0);
    let resume = |now: &str| {
        let now = now.parse().unwrap();
        am_engine::scheduler::resume_trigger(&store, owner(), &entry().id, now).unwrap();
    };
    resume(MONDAY);

    clock.set(FIRST);
    ticks.tick().await.unwrap();
    assert_eq!(
        asked.load(Ordering::SeqCst),
        2,
        "the third is not asked for"
    );
    assert_eq!(entry().state, "paused:budget");
    assert!(entry().resume.is_some(), "the list says how to resume it");
    let run = store.reader().unwrap().load_runs("paid").unwrap().remove(0);
    let items = store.reader().unwrap().inbox_items(&run.id).unwrap();
    assert_eq!(items.len(), 1, "{items:?}");
    let body = items[0].body.words();
    assert!(
        body.contains("This Source's active schedule is paused (budget) until you resume it"),
        "{body}"
    );

    // Nothing starts while the cap pauses it, on time or caught up.
    for at in [SECOND, "2027-01-20T12:00:00Z"] {
        clock.set(at);
        ticks.tick().await.unwrap();
    }
    assert_eq!(driver.asks.lock().unwrap().len(), 1);
    // The writer refuses one too, whoever asks for it.
    let mark = StopMark::now(&store).unwrap();
    let refused = begin_load(&store, first_schedule(), &paid_spec(), mark);
    assert!(refused.is_err());

    resume("2027-01-20T12:00:00Z");
    clock.set("2027-01-26T08:00:01Z");
    ticks.tick().await.unwrap();
    assert_eq!(driver.asks.lock().unwrap().len(), 2);
    assert_eq!(
        origins(&w.env.layout.state_db(), "paid"),
        vec![("scheduled".to_string(), "failed".to_string()); 2]
    );
    drop(opened);
}
