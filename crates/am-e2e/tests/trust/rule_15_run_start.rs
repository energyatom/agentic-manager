//! RULE-15 trust test, epic 4 story 1 (ticket verify (5); plan matrix row
//! "API start"; owner answer (5); AD-14, AD-15, AD-19, AD-20): the run
//! start over the API is a CLI-class Human route with an idempotency key.
//!
//! - `POST /api/v1/runs` with the CLI token and `{workflow,
//!   idempotencyKey}` starts a run as the owner (`Actor::Human`), origin
//!   `manual`, queued behind the workflow's active run (story 3.8); the
//!   same key again starts nothing more and names the same run.
//! - Story 5.7 (owner, 2026-12-29): so may the signed-in window's session,
//!   for Run now, on this route only; each such start is audited
//!   `run.started_from_app`. With neither, or half a session, or on a held
//!   project, it is refused and no run is written.
//! - `agentic run` also records origin `manual` and queues behind the
//!   active run.
//! - No start touches a stop (owner answer (4)): no stop request file is
//!   written or removed.
//!
//! API (besides `../engine/support/schedule.rs`):
//!
//! ```text
//! POST /api/v1/runs   (RouteClass::CliClass, changes state)
//!     body am_api::RunStartBody { workflow: String, idempotency_key: String }   // camelCase
//!     2xx  am_api::RunStartDto { run_id: String, status: String }             // camelCase; status "running" | "queued"
//! AppStateBuilder::run_driver(Arc<dyn am_domain::RunDriver>)
//! am_app::serve_driver::ServeDriver::holding(ctx: RunContext, root: PathBuf, store: Arc<Store>,
//!     unsaved: UnsavedStop)                                               // the store's
//! ```
//!
//! FakeLlm only; no network beyond 127.0.0.1. Written before the route
//! exists (tester, 2026-12-12).
#![forbid(unsafe_code)]

#[path = "../engine/support/mod.rs"]
mod support;

#[path = "../engine/support/schedule.rs"]
mod schedule;

#[path = "support/server.rs"]
mod server;

use std::path::{Path, PathBuf};
use std::sync::Arc;

use am_api::RunStartDto;
use am_app::cli::RunContext;
use am_domain::{Clock, RunDriver};
use am_server::{AppState, FixtureRoute, bind, router_with_fixture, serve_router};
use am_store::{Reader, Store, WriteCommand};
use am_testkit::{FakeClock, FakeProjectIdentity, FakeTerminal};
use schedule::*;
use server::{RUNS, TOKEN_HEADER, files_under, raw, req};
use support::*;

const WORKFLOW: &str = "hello";

struct Served {
    cli: Cli,
    root: PathBuf,
    db: PathBuf,
    store: Arc<Store>,
    state: AppState,
    port: u16,
    active: String,
}

/// The fixture copied and opened once, an active run of [`WORKFLOW`] in
/// it, and a server holding it with am-app's run driver.
async fn served() -> Served {
    served_as(true).await
}

/// [`served`]; not `confirmed`: the project is held, as on its first load.
async fn served_as(confirmed: bool) -> Served {
    let cli = cli();
    let root = cli.copy_of("scheduled");
    if confirmed {
        cli.open_confirmed(&root);
    } else {
        cli.open_once(&root);
    }
    let db = cli.db(&root);
    let store = Arc::new(Store::open(&db).unwrap());
    let active = am_store::new_id();
    store
        .writer()
        .exec(
            owner(),
            WriteCommand::CreateRun {
                run_id: active.clone(),
                workflow: WORKFLOW.into(),
                origin: "manual".into(),
                steps: vec!["greet".into()],
                config_hash: None,
                accounts_sha256: None,
                destinations: vec![],
                branches: vec![],
                hand_offs: vec![],
            },
        )
        .unwrap();
    let clock = FakeClock::at(CLOCK);
    let ctx = RunContext {
        places: cli.places.clone(),
        identity: Arc::new(FakeProjectIdentity::new("Test Mac")),
        terminal: Box::new(FakeTerminal::new()),
        providers: am_app::cli::fixed(local(hanging())),
        clock: clock.clone(),
        limits: am_engine::limits::ExecLimits::new(),
        raw_stream: None,
    };
    let hold = store.unsaved_stop();
    let driver: Arc<dyn RunDriver> =
        am_app::serve_driver::ServeDriver::holding(ctx, root.clone(), store.clone(), hold);
    let (listener, port) = bind(0).await.unwrap();
    let state = AppState::builder(port)
        .clock(clock as Arc<dyn Clock>)
        .project_db(db.clone())
        .run_driver(driver)
        .build();
    let router = router_with_fixture(state.clone(), FixtureRoute::new());
    tokio::spawn(async move {
        let _ = serve_router(listener, router, std::future::pending()).await;
    });
    Served {
        cli,
        root,
        db,
        store,
        state,
        port,
        active,
    }
}

impl Served {
    fn token(&self) -> String {
        self.state.cli_token().expose().to_string()
    }

    async fn post(&self, headers: Vec<(&str, String)>, body: &str) -> server::Resp {
        let mut h = vec![("Host", format!("127.0.0.1:{}", self.port))];
        h.extend(headers);
        raw(self.port, req("POST", RUNS, &h, body)).await
    }

    async fn start(&self, key: &str) -> server::Resp {
        self.post(
            vec![(TOKEN_HEADER, self.token())],
            &format!(r#"{{"workflow":"{WORKFLOW}","idempotencyKey":"{key}"}}"#),
        )
        .await
    }

    /// A signed-in window's headers.
    async fn window(&self) -> Vec<(&'static str, String)> {
        let (cookie, csrf) = self.session().await;
        vec![
            ("Cookie", cookie),
            ("X-AM-CSRF", csrf),
            ("Origin", format!("http://127.0.0.1:{}", self.port)),
        ]
    }

    fn headers(&self, window: &[(&'static str, String)]) -> Vec<(&'static str, String)> {
        let mut h = vec![("Host", format!("127.0.0.1:{}", self.port))];
        h.extend(window.iter().cloned());
        h
    }

    /// Run now pressed in the window.
    async fn press(&self, window: &[(&'static str, String)], key: &str) -> server::Resp {
        raw(
            self.port,
            req("POST", RUNS, &self.headers(window), &start_body(key)),
        )
        .await
    }

    async fn session(&self) -> (String, String) {
        let code = self.state.issue_launch_code();
        let origin = format!("http://127.0.0.1:{}", self.port);
        let r = raw(
            self.port,
            req(
                "POST",
                server::SESSION,
                &[
                    ("Host", format!("127.0.0.1:{}", self.port)),
                    ("Origin", origin),
                ],
                &format!(r#"{{"code":"{code}"}}"#),
            ),
        )
        .await;
        assert_eq!(r.status, 200, "{}", r.text());
        let cookie = r.header("set-cookie")[0]
            .split(';')
            .next()
            .unwrap()
            .to_string();
        let csrf = serde_json::from_str::<serde_json::Value>(&r.body).unwrap()["csrf"]
            .as_str()
            .unwrap()
            .to_string();
        (cookie, csrf)
    }
}

fn start_body(key: &str) -> String {
    format!(r#"{{"workflow":"{WORKFLOW}","idempotencyKey":"{key}"}}"#)
}

fn runs_of_wf(db: &Path) -> Vec<am_store::RunRow> {
    runs_of(db, WORKFLOW)
}

fn stop_files(s: &Served) -> Vec<PathBuf> {
    let layout = s.cli.layout(&s.root).unwrap();
    files_under(layout.dir())
        .into_iter()
        .filter(|p| p.to_string_lossy().contains("stop"))
        .collect()
}

/// Verify (5): the CLI token's start of `hello` while it has an active run
/// is queued behind it, origin `manual`, as the owner; the same key again
/// names the same run and adds none; no stop file appears or goes.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_run_start_with_the_cli_token_queues_behind_the_active_run_once_per_key() {
    let s = served().await;
    let stops_before = stop_files(&s);

    let r = s.start("key-one").await;
    assert!((200..300).contains(&r.status), "{}", r.text());
    assert!(r.body.contains("\"runId\""), "camelCase: {}", r.body);
    let first: RunStartDto = serde_json::from_str(&r.body).unwrap();
    assert_eq!(first.status, "queued");
    assert_ne!(first.run_id, s.active);

    let again: RunStartDto = serde_json::from_str(&s.start("key-one").await.body).unwrap();
    assert_eq!(
        again.run_id, first.run_id,
        "the same key names the same run"
    );

    let runs = runs_of_wf(&s.db);
    assert_eq!(runs.len(), 2, "one run per key: {runs:#?}");
    let reader = Reader::open(&s.db).unwrap();
    let queued = reader.run(&first.run_id).unwrap().unwrap();
    assert_eq!(queued.status, "queued");
    assert_eq!(
        reader.run_origin(&first.run_id).unwrap().unwrap().origin,
        "manual"
    );
    drop(reader);
    let j = journal(&s.db);
    // Review (2026-12-12): the run's own creation entry carries the person.
    let entry: Vec<_> = j
        .audit
        .iter()
        .filter(|e| {
            e["target"] == first.run_id.as_str()
                && (e["action"] == "run.queued" || e["action"] == "run.created")
        })
        .collect();
    assert_eq!(entry.len(), 1, "the start is audited once: {entry:#?}");
    assert_eq!(entry[0]["actor"]["kind"], "human", "{}", entry[0]);
    assert_eq!(stop_files(&s), stops_before, "no start touches a stop");

    // Another key is another run.
    let other: RunStartDto = serde_json::from_str(&s.start("key-two").await.body).unwrap();
    assert_ne!(other.run_id, first.run_id);
    assert_eq!(runs_of_wf(&s.db).len(), 3);
    let _ = &s.store;
}

/// The audit's entries that a run was started from the app.
fn app_entries(s: &Served) -> Vec<serde_json::Value> {
    let mut entries = journal(&s.db).audit;
    entries.retain(|e| e["action"] == "run.started_from_app");
    entries
}

/// Epic org-seats-ui story 7 (owner, 2026-12-29: allowed on this one
/// route): the signed-in window (cookie, CSRF value, the served Origin)
/// starts a run as the owner. A double-click (two requests at once) and a
/// retry, all with one key, start one run. The start is recorded once as
/// made from the app, in the audit and for History; the CLI token's is not.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn the_signed_in_window_starts_one_run_per_key_and_it_is_recorded_as_from_the_app() {
    let s = served().await;
    let window = s.window().await;
    let (one, two) = tokio::join!(s.press(&window, "key-ui"), s.press(&window, "key-ui"));
    let retry = s.press(&window, "key-ui").await;
    let ids: Vec<String> = [one, two, retry]
        .iter()
        .map(|r| {
            assert!((200..300).contains(&r.status), "{}", r.text());
            let dto: RunStartDto = serde_json::from_str(&r.body).unwrap();
            assert_eq!(dto.status, "queued", "behind the active run");
            dto.run_id
        })
        .collect();
    assert!(ids.iter().all(|id| *id == ids[0]), "{ids:?}");
    assert_eq!(runs_of_wf(&s.db).len(), 2, "one run, and the active one");

    let j = journal(&s.db);
    let entry = j
        .audit
        .iter()
        .find(|e| e["target"] == ids[0].as_str() && e["action"] == "run.queued")
        .expect("audited");
    assert_eq!(entry["actor"]["kind"], "human", "{entry}");

    let cli = s.start("key-cli").await;
    assert!((200..300).contains(&cli.status), "{}", cli.text());
    let app = app_entries(&s);
    assert_eq!(app.len(), 1, "{app:#?}");
    assert_eq!(app[0]["target"], ids[0].as_str());
    assert_eq!(app[0]["actor"]["kind"], "human");
    assert_eq!(app[0]["args"]["workflow"], WORKFLOW);
    let history = am_app::config_edit::editor(&s.root, &s.store)
        .history()
        .unwrap();
    assert_eq!(history.starts.len(), 1, "{:#?}", history.starts);
    let shown = &history.starts[0];
    assert_eq!(
        (
            shown.run_id.as_str(),
            shown.workflow.as_str(),
            shown.who.as_str()
        ),
        (ids[0].as_str(), WORKFLOW, "You")
    );
}

/// A window that goes away before its answer (a reload, a lost connection)
/// and asks again with the same key still has one run, recorded once.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_press_whose_answer_is_lost_and_its_retry_start_one_run() {
    use tokio::io::AsyncWriteExt;
    let s = served().await;
    let window = s.window().await;
    for n in 0..10 {
        let key = format!("key-lost-{n}");
        let mut lost = tokio::net::TcpStream::connect(("127.0.0.1", s.port))
            .await
            .unwrap();
        let ask = req("POST", RUNS, &s.headers(&window), &start_body(&key));
        lost.write_all(ask.as_bytes()).await.unwrap();
        // Gone at another moment of the start each time.
        tokio::time::sleep(std::time::Duration::from_millis(n * 4)).await;
        drop(lost);
        let r = s.press(&window, &key).await;
        assert!((200..300).contains(&r.status), "{}", r.text());
    }
    // The start whose answer was lost has ended by the time its retry is
    // answered: starts are one at a time.
    assert_eq!(runs_of_wf(&s.db).len(), 11, "one run a key");
    assert_eq!(app_entries(&s).len(), 10);
}

/// Two presses before a stop: the first still being planned, the second
/// waiting its turn behind it. The stop refuses both.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_start_that_waits_behind_another_does_not_outlive_a_stop() {
    let s = served().await;
    let (entered, planning) = std::sync::mpsc::channel::<()>();
    let (open, gate) = std::sync::mpsc::channel::<()>();
    let gate = std::sync::Mutex::new(gate);
    let fixed = am_app::cli::fixed(local(hanging()));
    let ctx = RunContext {
        places: s.cli.places.clone(),
        identity: Arc::new(FakeProjectIdentity::new("Test Mac")),
        terminal: Box::new(FakeTerminal::new()),
        providers: Arc::new(move |wiring| {
            let _ = entered.send(());
            let _ = gate.lock().unwrap().recv();
            fixed(wiring)
        }),
        clock: FakeClock::at(CLOCK),
        limits: am_engine::limits::ExecLimits::new(),
        raw_stream: None,
    };
    let hold = s.store.unsaved_stop();
    let driver =
        am_app::serve_driver::ServeDriver::holding(ctx, s.root.clone(), s.store.clone(), hold);
    let press = |key: &str| {
        tokio::spawn(driver.start(am_domain::RunStartRequest::Manual {
            workflow: WORKFLOW.into(),
            key: key.into(),
            by: owner(),
            from_app: true,
        }))
    };
    let first = press("key-planning");
    tokio::task::spawn_blocking(move || planning.recv().unwrap())
        .await
        .unwrap();
    let second = press("key-waiting");
    tokio::time::sleep(std::time::Duration::from_millis(100)).await;
    driver.cancel_all();
    // The gate stays open from here.
    drop(open);
    for start in [first, second] {
        let refused = start.await.unwrap().expect_err("pressed before the stop");
        assert!(refused.is_stopped(), "{refused:?}");
    }
    assert_eq!(runs_of_wf(&s.db).len(), 1, "only the active one");
    assert_eq!(keys(&s.db), 0);
}

/// A project that is held starts nothing from the window either.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_held_project_refuses_the_windows_start_and_writes_no_run() {
    let s = served_as(false).await;
    let window = s.window().await;
    let before = journal(&s.db);
    let r = s.press(&window, "key-held").await;
    assert_eq!(r.status, 422, "{}", r.text());
    server::any_envelope(&r, 422);
    assert!(r.body.contains("run-not-started"), "{}", r.body);
    assert!(r.body.contains("confirm"), "it says why: {}", r.body);
    assert_eq!(journal(&s.db).runs, before.runs);
    assert!(app_entries(&s).is_empty());
    assert_eq!(keys(&s.db), 0);
}

/// Without the CLI token or the whole signed-in session the start is refused
/// with the envelope and nothing is written: a session with no CSRF value, a
/// wrong one or another page's Origin, and no credential at all.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_run_start_without_a_credential_is_refused_and_writes_nothing() {
    let s = served().await;
    let before = journal(&s.db);
    let body = format!(r#"{{"workflow":"{WORKFLOW}","idempotencyKey":"key-ui"}}"#);
    let (cookie, csrf) = s.session().await;
    let origin = format!("http://127.0.0.1:{}", s.port);
    let refusals = [
        s.post(
            vec![("Cookie", cookie.clone()), ("Origin", origin.clone())],
            &body,
        )
        .await,
        s.post(
            vec![
                ("Cookie", cookie.clone()),
                ("X-AM-CSRF", "wrong".into()),
                ("Origin", origin.clone()),
            ],
            &body,
        )
        .await,
        s.post(
            vec![
                ("Cookie", cookie),
                ("X-AM-CSRF", csrf),
                ("Origin", server::EVIL.into()),
            ],
            &body,
        )
        .await,
        s.post(vec![], &body).await,
    ];
    for r in &refusals {
        assert!(r.status == 401 || r.status == 403, "refused: {}", r.text());
        server::any_envelope(r, r.status);
    }
    let after = journal(&s.db);
    assert_eq!(after.runs, before.runs, "no run");
    assert_eq!(after.audit, before.audit, "nothing written");
}

/// A body that names no workflow, or no key, is refused with nothing
/// written (the key is required: a retry must be recognisable).
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_run_start_needs_a_workflow_and_an_idempotency_key() {
    let s = served().await;
    let before = journal(&s.db);
    for body in [
        format!(r#"{{"workflow":"{WORKFLOW}"}}"#),
        r#"{"idempotencyKey":"key-x"}"#.to_string(),
        r#"{"workflow":"no-such-workflow","idempotencyKey":"key-y"}"#.to_string(),
    ] {
        let r = s.post(vec![(TOKEN_HEADER, s.token())], &body).await;
        assert!((400..500).contains(&r.status), "{body}: {}", r.text());
        server::any_envelope(&r, r.status);
    }
    assert_eq!(journal(&s.db).runs, before.runs);
}

/// Verify (5): `agentic run` of `hello` while it has an active run records
/// origin `manual` and is queued behind it.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn agentic_run_records_origin_manual_and_queues_behind_the_active_run() {
    let cli = cli();
    let root = cli.copy_of("scheduled");
    cli.open_confirmed(&root);
    let db = cli.db(&root);
    let active = am_store::new_id();
    {
        let store = Store::open(&db).unwrap();
        store
            .writer()
            .exec(
                owner(),
                WriteCommand::CreateRun {
                    run_id: active.clone(),
                    workflow: WORKFLOW.into(),
                    origin: "manual".into(),
                    steps: vec!["greet".into()],
                    config_hash: None,
                    accounts_sha256: None,
                    destinations: vec![],
                    branches: vec![],
                    hand_offs: vec![],
                },
            )
            .unwrap();
    }
    let ran = cli.run(&root, WORKFLOW, local(never())).await;
    // `agentic run` names the run it queues behind on the same line:
    // `run <id> queued behind run <id>`; its first three words are read.
    let line = ran
        .out
        .lines()
        .find(|l| l.starts_with("run "))
        .unwrap_or_else(|| panic!("no `run <id> <status>` line: {}", ran.all()));
    let words: Vec<&str> = line.split_whitespace().collect();
    let (id, status) = (words[1].to_string(), words[2].to_string());
    assert_eq!(status, "queued", "{}", ran.all());
    let reader = Reader::open(&db).unwrap();
    assert_eq!(reader.run_origin(&id).unwrap().unwrap().origin, "manual");
    assert_eq!(reader.run(&active).unwrap().unwrap().status, "running");
}

/// The fixture copied and opened once with no run, and am-app's driver on
/// it, its seat's model hanging.
fn bare_driver(
    cli: &Cli,
) -> (
    PathBuf,
    PathBuf,
    Arc<Store>,
    Arc<dyn RunDriver>,
    Arc<am_testkit::FakeLlm>,
) {
    let root = cli.copy_of("scheduled");
    cli.open_confirmed(&root);
    let db = cli.db(&root);
    let store = Arc::new(Store::open(&db).unwrap());
    let llm = hanging();
    let ctx = RunContext {
        places: cli.places.clone(),
        identity: Arc::new(FakeProjectIdentity::new("Test Mac")),
        terminal: Box::new(FakeTerminal::new()),
        providers: am_app::cli::fixed(local(llm.clone())),
        clock: FakeClock::at(CLOCK),
        limits: am_engine::limits::ExecLimits::new(),
        raw_stream: None,
    };
    let hold = store.unsaved_stop();
    let driver: Arc<dyn RunDriver> =
        am_app::serve_driver::ServeDriver::holding(ctx, root.clone(), store.clone(), hold);
    (root, db, store, driver, llm)
}

/// The driven run's one model call is in flight: every transition before
/// it (its reservation and `sent` entry) committed before the call (AD-8),
/// and the hanging call writes nothing more, so the journal holds still
/// from here until the run is cancelled.
async fn until_in_flight(llm: &am_testkit::FakeLlm) {
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(30);
    while llm.calls() < 1 {
        assert!(
            std::time::Instant::now() < deadline,
            "the driven run never made its model call"
        );
        tokio::time::sleep(std::time::Duration::from_millis(5)).await;
    }
}

fn manual(workflow: &str, key: &str) -> am_domain::RunStartRequest {
    am_domain::RunStartRequest::Manual {
        workflow: workflow.into(),
        key: key.into(),
        by: owner(),
        from_app: false,
    }
}

fn keys(db: &Path) -> i64 {
    rusqlite::Connection::open(db)
        .unwrap()
        .query_row("SELECT count(*) FROM run_start_keys", [], |r| r.get(0))
        .unwrap()
}

/// The status of `run_id` once it is `cancelled` (within 4 s).
async fn cancelled(db: &Path, run_id: &str) -> String {
    let mut status = String::new();
    for _ in 0..400 {
        status = Reader::open(db)
            .unwrap()
            .run(run_id)
            .unwrap()
            .unwrap()
            .status;
        if status == "cancelled" {
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(10)).await;
    }
    status
}

/// Review (2026-12-12), story 4.4 (owner, 2026-12-12: "a manual start runs
/// only that run and never clears the global stop"): the driver's own
/// stop. With Stop everything persisted (the route and the loop persist it
/// before `cancel_all`), `cancel_all` cancels the token of a run it drives
/// (the run ends `cancelled`); a scheduled start is then refused in words,
/// writing no run; a person's manual start runs, only that run, on a fresh
/// token, and leaves the flag set; a later `cancel_all` cancels it too.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn the_serve_drivers_stop_cancels_its_runs_and_refuses_starts_that_are_not_a_persons() {
    let cli = cli();
    let (_root, db, store, driver, _llm) = bare_driver(&cli);
    let started = driver.start(manual(WORKFLOW, "key-a")).await.unwrap();
    let am_domain::RunStarted::Started { run_id } = started else {
        panic!("{started:?}");
    };
    assert_eq!(driver.driving(), vec![run_id.clone()]);

    store
        .writer()
        .exec(owner(), WriteCommand::SetGlobalStop { nonce: None })
        .unwrap();
    driver.cancel_all();
    assert_eq!(cancelled(&db, &run_id).await, "cancelled");

    let before = journal(&db);
    let keys_before = keys(&db);
    let refused = driver
        .start(am_domain::RunStartRequest::Scheduled {
            workflow: WORKFLOW.into(),
            trigger_id: "t".into(),
            fire: Default::default(),
        })
        .await
        .unwrap_err();
    assert!(refused.is_stopped(), "{refused}");
    assert!(refused.0.contains("agentic stop --release"), "{refused}");
    assert_eq!(journal(&db).runs, before.runs, "no run");
    assert_eq!(keys(&db), keys_before, "no key");

    let second = driver.start(manual(WORKFLOW, "key-b")).await.unwrap();
    let am_domain::RunStarted::Started { run_id: second } = second else {
        panic!("{second:?}");
    };
    assert!(
        Reader::open(&db).unwrap().global_stop().unwrap().is_some(),
        "a manual start never clears the flag"
    );
    driver.cancel_all();
    assert_eq!(
        cancelled(&db, &second).await,
        "cancelled",
        "a later stop reaches a run started in the hold"
    );
}

/// Review (2026-12-12): a refused start leaves no key (the key is recorded
/// only once its run exists), so the same key later starts its run; and a
/// key that started a run of one workflow is refused for another, writing
/// nothing.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_refused_start_leaves_no_key_and_a_key_names_one_workflow() {
    let cli = cli();
    let (root, db, _store, driver, llm) = bare_driver(&cli);
    // Refused while planning: the workflow's seat is no longer known.
    let wf = root.join("workflows/hello.yaml");
    let text = std::fs::read_to_string(&wf).unwrap();
    std::fs::write(&wf, text.replace("seat: alpha", "seat: nobody-here")).unwrap();
    assert!(driver.start(manual(WORKFLOW, "key-c")).await.is_err());
    assert_eq!(keys(&db), 0, "a refused start leaves no key");
    assert!(journal(&db).runs.is_empty());
    std::fs::write(&wf, &text).unwrap();

    let started = driver.start(manual(WORKFLOW, "key-c")).await.unwrap();
    let am_domain::RunStarted::Started { run_id } = started else {
        panic!("{started:?}");
    };
    assert_eq!(keys(&db), 1);
    // The run just started is driven in its own task: compare only once it
    // holds still (CI flake 2026-12-12: its reservation and `sent` entries
    // landed between the two reads).
    until_in_flight(&llm).await;

    let before = journal(&db);
    let other = driver
        .start(manual("another-workflow", "key-c"))
        .await
        .unwrap_err();
    assert!(other.0.contains(WORKFLOW), "{other}");
    let after = journal(&db);
    assert_eq!(after.runs, before.runs);
    assert_eq!(after.audit, before.audit, "nothing written");
    assert_eq!(
        driver.start(manual(WORKFLOW, "key-c")).await.unwrap(),
        am_domain::RunStarted::Started { run_id }
    );
    driver.cancel_all();
}

/// Review (2026-12-12): a key outside the rule (empty, over 200
/// characters, a control character) is refused before anything is planned
/// or driven: no run, no key.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_bad_idempotency_key_starts_nothing_and_writes_nothing() {
    let cli = cli();
    let (_root, db, _store, driver, _llm) = bare_driver(&cli);
    let before = journal(&db);
    for key in [String::new(), "k".repeat(201), "bad\u{7}key".to_string()] {
        let refused = driver.start(manual(WORKFLOW, &key)).await.unwrap_err();
        assert!(refused.0.contains("idempotency key"), "{refused}");
    }
    let after = journal(&db);
    assert_eq!(after.runs, before.runs, "no run");
    assert_eq!(after.audit, before.audit, "nothing written");
    assert_eq!(keys(&db), 0, "no key");
}
