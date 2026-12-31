//! Epic 4 story 1, the tracer (ticket verify (1); plan matrix rows "New
//! trigger", "Fire", "Duplicate fire"; AD-8, AD-18, AD-19): a new trigger
//! starts `paused:owner` and `agentic schedules list` shows it paused with
//! the words to resume it; after the person's resume, the loop's tick at
//! the fire time starts exactly one run with origin `scheduled` as
//! `System(scheduler)`; a fire while that run is active is skipped (an
//! audited `trigger.skipped` and a log line); `last_fired` and `next_fire`
//! survive a store reopen and a new loop. The scheduled create is refused
//! in the writer while the workflow has any unfinished run.
//!
//! The tracer runs on the fixture `fixtures/projects/scheduled` through
//! am-app's own config source and run driver; the other tests use the
//! rig's `FakeDriver` on engine plans. API pinned in
//! `support/schedule.rs`, plus (am-app):
//!
//! ```text
//! am_app::schedules::config_source(root: PathBuf) -> am_engine::scheduler::ConfigSource
//! am_app::serve_driver::ServeDriver::new(ctx: am_app::cli::RunContext, root: PathBuf,
//!     store: Arc<am_store::Store>) -> Arc<ServeDriver>            // impl am_domain::RunDriver
//! am_app::cli::schedules(args: &[String], places: &Places, out: &mut dyn Write,
//!     err: &mut dyn Write) -> i32                                  // `agentic schedules list --project <root>`
//! ```
//!
//! FakeClock and FakeLlm only; no network, no key. Written before the loop
//! exists (tester, 2026-12-12).
#![forbid(unsafe_code)]

#[path = "support/mod.rs"]
mod support;

#[path = "support/schedule.rs"]
mod schedule;

use std::path::Path;
use std::sync::{Arc, OnceLock};

use am_app::cli::RunContext;
use am_app::serve_driver::ServeDriver;
use am_domain::{BoxFuture, RunDriver, RunDriverError, RunStartRequest, RunStarted};
use am_engine::scheduler::{CatchUp, ScheduleLoop, UnsavedStop};
use am_store::{Reader, Store, WriteCommand};
use am_testkit::{FakeClock, FakeProjectIdentity, FakeTerminal};
use schedule::*;
use support::*;

/// `agentic schedules list --project <root>`.
fn schedules_list(cli: &Cli, root: &Path) -> Ran {
    let argv = vec![
        "list".to_string(),
        "--project".to_string(),
        root.to_string_lossy().into_owned(),
    ];
    let (mut out, mut err) = (Vec::new(), Vec::new());
    let code = am_app::cli::schedules(&argv, &cli.places, &mut out, &mut err);
    Ran {
        code,
        out: String::from_utf8(out).unwrap(),
        err: String::from_utf8(err).unwrap(),
    }
}

/// The serve loop of the copy at `root`: am-app's config source and run
/// driver on `store`, the seat's model `provider`, the clock `clock`.
fn serve_loop(
    cli: &Cli,
    root: &Path,
    store: &Arc<Store>,
    clock: &Arc<FakeClock>,
    provider: Arc<dyn am_domain::LlmProvider>,
) -> ScheduleLoop {
    let ctx = RunContext {
        places: cli.places.clone(),
        identity: Arc::new(FakeProjectIdentity::new("Test Mac")),
        terminal: Box::new(FakeTerminal::new()),
        providers: am_app::cli::fixed(local(provider)),
        clock: clock.clone(),
        limits: am_engine::limits::ExecLimits::new(),
        raw_stream: None,
    };
    let driver = am_app::serve_driver::ServeDriver::new(ctx, root.to_path_buf(), store.clone());
    ScheduleLoop::new(am_engine::scheduler::LoopParts {
        clock: clock.clone() as Arc<dyn am_domain::Clock>,
        store: store.clone(),
        driver,
        config: am_app::schedules::config_source(root.to_path_buf()),
        stop: None,
        project: root.to_path_buf(),
    })
}

/// Verify (1), the tracer, end to end on the fixture: paused at load and
/// listed with its words, its next fire and how to resume it; resumed by
/// the person; one run at Tuesday 08:00 with origin `scheduled` as
/// `System(scheduler)`; the next Tuesday's fire, while that run still runs
/// (its model hangs), skipped with an audit entry and a log line; the list
/// then reads the words with the next fire; the state survives a restart.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn the_tracer_pauses_a_new_schedule_fires_it_once_after_the_resume_and_skips_a_fire_during_its_run()
 {
    let logs = capture();
    let cli = cli();
    let root = cli.copy_of("scheduled");
    cli.open_confirmed(&root);
    let db = cli.db(&root);
    let store = Arc::new(Store::open(&db).unwrap());
    let clock = FakeClock::at(MONDAY);
    let mut l = serve_loop(&cli, &root, &store, &clock, hanging());

    tick(&mut l).await;

    let e = entry(&db, "hello", 0);
    assert_eq!(e.state, "paused:owner", "{e:#?}");
    assert_eq!(e.words, TUESDAY_WORDS);
    assert_eq!(e.next_fire.as_deref(), Some(FIRST_FIRE));
    let resume_words = format!("agentic schedules resume {}", e.id);
    // Story 4.3 (DR-318): the resume words name the command and say that
    // `agentic serve` must be stopped first.
    let resume = e
        .resume
        .clone()
        .expect("a paused schedule says how to resume it");
    assert!(resume.contains(&resume_words), "{resume}");
    assert!(
        resume.contains("agentic serve") && resume.contains("stopped first"),
        "{resume}"
    );
    let listed = schedules_list(&cli, &root);
    assert_eq!(listed.code, 0, "{}", listed.all());
    for want in [
        e.id.as_str(),
        TUESDAY_WORDS,
        "paused",
        &resume_words,
        "agentic serve",
        FIRST_FIRE,
    ] {
        assert!(listed.out.contains(want), "`{want}` in:\n{}", listed.all());
    }
    assert!(
        runs_of(&db, "hello").is_empty(),
        "a paused schedule never fires"
    );

    resume_trigger(&store, &e.id, MONDAY);
    clock.set("2026-12-15T08:00:00Z");
    tick(&mut l).await;

    let runs = runs_of(&db, "hello");
    assert_eq!(runs.len(), 1, "exactly one run: {runs:#?}");
    let run = runs[0].id.clone();
    let origin = Reader::open(&db)
        .unwrap()
        .run_origin(&run)
        .unwrap()
        .unwrap();
    assert_eq!(origin.origin, "scheduled");
    assert_eq!(created_by(&db, &run), scheduler_json());
    let e = entry(&db, "hello", 0);
    assert_eq!(e.state, "active");
    assert_eq!(e.last_fired.as_deref(), Some(FIRST_FIRE));
    assert_eq!(e.next_fire.as_deref(), Some(SECOND_FIRE));

    clock.set("2026-12-22T08:00:00Z");
    tick(&mut l).await;

    assert_eq!(
        runs_of(&db, "hello").len(),
        1,
        "the fire during the run is skipped"
    );
    let skipped = skips(&db);
    assert_eq!(skipped.len(), 1, "{skipped:#?}");
    assert_eq!(skipped[0]["target"], e.id.as_str());
    assert!(
        names(&skipped[0], &run),
        "the skip names the run: {}",
        skipped[0]
    );
    assert!(
        !skip_lines(&logs, &e.id).is_empty(),
        "a log line:\n{}",
        logs.text()
    );
    assert!(
        journal(&db).items.is_empty(),
        "a driven run raises no notice"
    );
    let listed = schedules_list(&cli, &root);
    assert!(listed.out.contains(TUESDAY_WORDS), "{}", listed.all());
    assert!(
        listed.out.contains(THIRD_FIRE),
        "the next fire: {}",
        listed.all()
    );

    // A restart: a new store and a new loop at the same instant fire
    // nothing again, and the trigger keeps its state and times.
    drop(l);
    drop(store);
    let store = Arc::new(Store::open(&db).unwrap());
    let mut again = serve_loop(&cli, &root, &store, &clock, hanging());
    tick(&mut again).await;
    let after = entry(&db, "hello", 0);
    assert_eq!(after.id, e.id);
    assert_eq!(after.state, "active");
    assert_eq!(after.last_fired.as_deref(), Some(FIRST_FIRE));
    assert_eq!(after.next_fire.as_deref(), Some(THIRD_FIRE));
    assert_eq!(runs_of(&db, "hello").len(), 1);
}

/// Matrix "Fire": one run at the fire time, its fire recorded, `last_fired`
/// and `next_fire` persisted; a second tick at the same instant fires
/// nothing more; after a store reopen and a new loop, the next due time
/// fires once more (the persisted next fire is what the new loop reads).
#[tokio::test]
async fn a_due_trigger_fires_one_scheduled_run_and_its_times_survive_a_reopen() {
    let s = shared();
    let clock = FakeClock::at(MONDAY);
    let config = Config::valid(vec![spec(WF, 0, TUESDAY_8)]);
    let driver = FakeDriver::new(&s.db).with(one_step(texts(&["done"])));
    let mut l = schedule_loop(&s.store, &clock, driver.clone(), &config);
    tick(&mut l).await;
    let id = entry(&s.db, WF, 0).id;
    resume_trigger(&s.store, &id, MONDAY);

    clock.set("2026-12-15T08:00:00Z");
    tick(&mut l).await;
    tick(&mut l).await;
    driver.settle();

    let runs = runs_of(&s.db, WF);
    assert_eq!(runs.len(), 1, "{runs:#?}");
    assert_eq!(runs[0].status, "succeeded");
    assert_eq!(driver.calls(), vec![format!("start:{WF}")]);
    let r = Reader::open(&s.db).unwrap();
    assert_eq!(
        r.run_origin(&runs[0].id).unwrap().unwrap().origin,
        "scheduled"
    );
    let fires = r.fires(&id).unwrap();
    assert_eq!(fires.len(), 1, "{fires:#?}");
    assert_eq!(fires[0].scheduled_for, FIRST_FIRE);
    let row = r.trigger(&id).unwrap().unwrap();
    assert_eq!(row.last_fired.as_deref(), Some(FIRST_FIRE));
    assert_eq!(row.next_fire.as_deref(), Some(SECOND_FIRE));
    drop(r);

    drop(l);
    let store = Arc::new(Store::open(&s.db).unwrap());
    let driver = FakeDriver::new(&s.db).with(one_step(texts(&["done"])));
    let mut l = schedule_loop(&store, &clock, driver.clone(), &config);
    tick(&mut l).await;
    assert!(driver.calls().is_empty(), "nothing due after the reopen");
    clock.set("2026-12-22T08:00:00Z");
    tick(&mut l).await;
    driver.settle();
    assert_eq!(runs_of(&s.db, WF).len(), 2);
    assert_eq!(
        Reader::open(&s.db)
            .unwrap()
            .trigger(&id)
            .unwrap()
            .unwrap()
            .next_fire
            .as_deref(),
        Some(THIRD_FIRE)
    );
}

/// Owner (1): a trigger nobody resumed never fires, whatever the time.
#[tokio::test]
async fn a_paused_trigger_never_fires() {
    let s = shared();
    let clock = FakeClock::at(MONDAY);
    let config = Config::valid(vec![spec(WF, 0, TUESDAY_8)]);
    let driver = FakeDriver::new(&s.db).with(one_step(never()));
    let mut l = schedule_loop(&s.store, &clock, driver.clone(), &config);
    for at in [MONDAY, "2026-12-15T08:00:00Z", "2026-12-22T08:00:30Z"] {
        clock.set(at);
        tick(&mut l).await;
    }
    assert!(driver.calls().is_empty(), "{:?}", driver.calls());
    assert!(runs_of(&s.db, WF).is_empty());
    assert_eq!(entry(&s.db, WF, 0).state, "paused:owner");
}

/// Matrix "Duplicate fire": the scheduled run is still running (this
/// process drives it; its model hangs) at the next due time: no run, one
/// `trigger.skipped` naming the trigger and the run, a log line, no Inbox
/// item, and the next fire moves on to the week after.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_fire_while_the_scheduled_run_is_active_is_skipped_audited_and_logged() {
    let logs = capture();
    let s = shared();
    let clock = FakeClock::at(MONDAY);
    let config = Config::valid(vec![spec(WF, 0, TUESDAY_8)]);
    let driver = FakeDriver::new(&s.db).with(one_step(hanging()));
    let mut l = schedule_loop(&s.store, &clock, driver.clone(), &config);
    tick(&mut l).await;
    let id = entry(&s.db, WF, 0).id;
    resume_trigger(&s.store, &id, MONDAY);
    clock.set("2026-12-15T08:00:00Z");
    tick(&mut l).await;
    let runs = runs_of(&s.db, WF);
    assert_eq!(runs.len(), 1);
    let run = runs[0].id.clone();
    assert!(driver.driving().contains(&run));

    clock.set("2026-12-22T08:00:00Z");
    tick(&mut l).await;

    assert_eq!(runs_of(&s.db, WF).len(), 1, "no second run");
    let skipped = skips(&s.db);
    assert_eq!(skipped.len(), 1, "{skipped:#?}");
    assert_eq!(skipped[0]["target"], id.as_str());
    assert!(names(&skipped[0], &run), "{}", skipped[0]);
    assert_eq!(skipped[0]["actor"], scheduler_json());
    assert!(!skip_lines(&logs, &id).is_empty(), "{}", logs.text());
    assert!(
        journal(&s.db).items.is_empty(),
        "{:#?}",
        journal(&s.db).items
    );
    assert_eq!(
        entry(&s.db, WF, 0).next_fire.as_deref(),
        Some(THIRD_FIRE),
        "the skipped fire is not caught up"
    );
    driver.cancel_all();
    driver.settle();
}

/// Story 4.5, through am-app's own driver: woken 6 hours after the Tuesday
/// fire, the catch-up run records origin `catch-up` as `System(scheduler)`;
/// the next Tuesday, while it still runs, a further catch-up starts nothing.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn the_serve_driver_records_a_missed_fire_as_a_catch_up_run() {
    let cli = cli();
    let root = cli.copy_of("scheduled");
    cli.open_confirmed(&root);
    let db = cli.db(&root);
    let store = Arc::new(Store::open(&db).unwrap());
    let clock = FakeClock::at(MONDAY);
    let mut l = serve_loop(&cli, &root, &store, &clock, hanging());
    tick(&mut l).await;
    let id = entry(&db, "hello", 0).id;
    resume_trigger(&store, &id, MONDAY);

    clock.set("2026-12-15T14:00:00Z");
    tick(&mut l).await;
    let runs = runs_of(&db, "hello");
    assert_eq!(runs.len(), 1, "{runs:#?}");
    let origin = Reader::open(&db)
        .unwrap()
        .run_origin(&runs[0].id)
        .unwrap()
        .unwrap();
    assert_eq!(origin.origin, "catch-up");
    assert_eq!(created_by(&db, &runs[0].id), scheduler_json());

    clock.set("2026-12-22T14:00:00Z");
    tick(&mut l).await;
    assert_eq!(runs_of(&db, "hello").len(), 1, "skipped, not queued");
    assert_eq!(skips(&db).len(), 1);
}

/// Story 12.32 (DR-586): the server's other tasks (Stop all in the app) set
/// the loop's hold too, at any moment: here during the first start of a
/// tick, which `inner` then has started. Nothing else of the tick starts.
struct StopsDuring {
    inner: Arc<FakeDriver>,
    unsaved: UnsavedStop,
}

impl RunDriver for StopsDuring {
    fn start(&self, request: RunStartRequest) -> BoxFuture<Result<RunStarted, RunDriverError>> {
        self.unsaved.hold();
        self.inner.start(request)
    }
    fn start_queued(&self, workflow: String) -> BoxFuture<Result<Option<String>, RunDriverError>> {
        self.inner.start_queued(workflow)
    }
    fn driving(&self) -> Vec<String> {
        self.inner.driving()
    }
    fn cancel_all(&self) {
        self.inner.cancel_all();
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_stop_the_app_could_not_save_holds_the_rest_of_a_tick() {
    let s = shared();
    let clock = FakeClock::at(MONDAY);
    // The second starts late enough to be a catch-up, the third on time.
    let config = Config::valid(vec![
        spec(WF, 0, TUESDAY_8),
        spec(WF, 1, "0 5 * * 2"),
        spec(WF, 2, TUESDAY_8),
    ]);
    let inner = FakeDriver::new(&s.db).with(one_step(texts(&["done"])));
    let unsaved = UnsavedStop::default();
    let driver = Arc::new(StopsDuring {
        inner: inner.clone(),
        unsaved: unsaved.clone(),
    });
    let mut l = schedule_loop(&s.store, &clock, driver, &config).holding(unsaved);
    tick(&mut l).await;
    for index in 0..3 {
        resume_trigger(&s.store, &entry(&s.db, WF, index).id, MONDAY);
    }
    let queue = WriteCommand::QueueRun {
        run_id: am_store::new_id(),
        workflow: "idle".into(),
        origin: "manual".into(),
    };
    s.store.writer().exec(owner(), queue).unwrap();
    clock.set("2026-12-15T08:00:00Z");
    tick(&mut l).await;
    tick(&mut l).await;
    inner.settle();
    assert_eq!(inner.calls(), [format!("start:{WF}")], "one start only");
    assert!(l.held());
    let fired = (0..3).filter(|i| entry(&s.db, WF, *i).last_fired.is_some());
    assert_eq!(fired.count(), 1);
}

/// Story 12.32: am-app's own driver sees that hold as it sees the saved
/// flag. A scheduled start is refused, in words that name no release, for
/// none ends it; a person's own start runs.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn the_serve_driver_refuses_a_schedules_start_under_a_stop_that_was_not_saved() {
    let cli = cli();
    let root = cli.copy_of("scheduled");
    cli.open_confirmed(&root);
    let db = cli.db(&root);
    let store = Arc::new(Store::open(&db).unwrap());
    let unsaved = UnsavedStop::default();
    // The stop comes while the first start is planned.
    let serving: Arc<OnceLock<Arc<ServeDriver>>> = Arc::default();
    let (stopped, hold) = (serving.clone(), unsaved.clone());
    let fakes = am_app::cli::fixed(local(hanging()));
    let ctx = RunContext {
        places: cli.places.clone(),
        identity: Arc::new(FakeProjectIdentity::new("Test Mac")),
        terminal: Box::new(FakeTerminal::new()),
        providers: Arc::new(move |wiring: &_| {
            if !hold.holds() {
                hold.hold();
                stopped.get().unwrap().cancel_all();
            }
            fakes(wiring)
        }),
        clock: FakeClock::at(MONDAY),
        limits: am_engine::limits::ExecLimits::new(),
        raw_stream: None,
    };
    let driver = ServeDriver::holding(ctx, root.clone(), store.clone(), unsaved.clone());
    assert!(serving.set(driver.clone()).is_ok());

    let scheduled = || RunStartRequest::Scheduled {
        workflow: "hello".into(),
        trigger_id: "t".into(),
        fire: Default::default(),
    };
    let across = driver.start(scheduled()).await.unwrap_err();
    assert!(unsaved.holds());
    let after = driver.start(scheduled()).await.unwrap_err();
    let queued = driver.start_queued("hello".into()).await.unwrap_err();
    for refused in [across, after, queued] {
        assert!(refused.is_stopped(), "{refused}");
        assert!(refused.0.contains("restart"), "{refused}");
        assert!(!refused.0.contains("--release"), "{refused}");
    }
    assert!(runs_of(&db, "hello").is_empty());

    let manual = RunStartRequest::Manual {
        workflow: "hello".into(),
        key: "key-a".into(),
        by: owner(),
        from_app: true,
    };
    let started = driver.start(manual).await.unwrap();
    assert!(matches!(started, RunStarted::Started { .. }), "{started:?}");
    assert_eq!(runs_of(&db, "hello").len(), 1);
    driver.cancel_all();
}

/// AD-18 catch-up: asleep over the fire time, `once` fires one run on
/// wake; `skip` fires nothing and moves the next fire on.
#[tokio::test]
async fn a_fire_missed_while_asleep_follows_the_catch_up_policy() {
    for (policy, runs) in [(CatchUp::Once, 1), (CatchUp::Skip, 0)] {
        let s = shared();
        let clock = FakeClock::at(MONDAY);
        let config = Config::valid(vec![am_engine::scheduler::ScheduleSpec {
            catch_up: policy,
            ..spec(WF, 0, TUESDAY_8)
        }]);
        let driver = FakeDriver::new(&s.db).with(one_step(texts(&["done"])));
        let mut l = schedule_loop(&s.store, &clock, driver.clone(), &config);
        tick(&mut l).await;
        resume_trigger(&s.store, &entry(&s.db, WF, 0).id, MONDAY);
        clock.set("2026-12-15T15:00:00Z");
        tick(&mut l).await;
        driver.settle();
        assert_eq!(runs_of(&s.db, WF).len(), runs, "{policy:?}");
        assert_eq!(
            entry(&s.db, WF, 0).next_fire.as_deref(),
            Some(SECOND_FIRE),
            "{policy:?}"
        );
    }
}

/// The skip is decided in the writer transaction that would create the
/// run: `CreateRun` with origin `scheduled` is refused, in words naming the
/// blocking run, with nothing written, while the workflow has a running
/// run, and also while it has only a queued one.
#[tokio::test]
async fn the_scheduled_create_is_refused_in_the_writer_while_the_workflow_has_an_unfinished_run() {
    let p = project();
    let create = |origin: &str, id: &str| WriteCommand::CreateRun {
        run_id: id.into(),
        workflow: WF.into(),
        origin: origin.into(),
        steps: vec!["work".into()],
        config_hash: None,
        accounts_sha256: None,
        destinations: vec![],
        branches: vec![],
        hand_offs: vec![],
    };
    let active = am_store::new_id();
    p.store
        .writer()
        .exec(owner(), create("manual", &active))
        .unwrap();
    let before = journal(&p.db);

    let refused = p
        .store
        .writer()
        .exec(scheduler(), create("scheduled", &am_store::new_id()))
        .expect_err("refused while a run is active");
    assert!(refused.to_string().contains(&active), "{refused}");
    let after = journal(&p.db);
    assert_eq!(after.runs, before.runs);
    assert_eq!(after.audit, before.audit, "nothing was written");

    // Only a queued run left: still refused, naming the queued run.
    let queued = am_store::new_id();
    p.store
        .writer()
        .exec(
            owner(),
            WriteCommand::QueueRun {
                run_id: queued.clone(),
                workflow: WF.into(),
                origin: "manual".into(),
            },
        )
        .unwrap();
    p.store
        .writer()
        .exec(
            engine(),
            WriteCommand::FinishRun {
                run_id: active.clone(),
                status: "cancelled".into(),
            },
        )
        .unwrap();
    let refused = p
        .store
        .writer()
        .exec(scheduler(), create("scheduled", &am_store::new_id()))
        .expect_err("refused while a run is queued");
    assert!(refused.to_string().contains(&queued), "{refused}");
    assert_eq!(runs_of(&p.db, WF).len(), 2);
}
