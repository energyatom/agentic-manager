//! Trust test, epic 4 story 1 (ticket verify (5), first part; plan matrix
//! row "Schedules route"; R1: CLI and API; AD-14, AD-15): the read-only
//! `GET /api/v1/schedules` (CLI class) returns the same entries and words
//! as `agentic schedules list` on the same project: each entry's id,
//! workflow, index, words, state, next fire and resume words, as
//! `Vec<am_api::ScheduleDto>` in camelCase. It only reads: POST, PUT and
//! DELETE are 405 and nothing changes.
//!
//! API (besides `../engine/support/schedule.rs`):
//!
//! ```text
//! GET /api/v1/schedules -> 200 Vec<am_api::ScheduleDto>   (RouteClass::CliClass, read)
//! am_api::ScheduleDto { id, workflow, index: u32, cron, timezone, words, state,
//!     next_fire: Option<String>, last_fired: Option<String>, resume: Option<String> }
//!     // serde camelCase: nextFire, lastFired
//! am_app::cli::schedules(args, places, out, err) -> i32     // `agentic schedules list --project <root>`
//! ```
//!
//! No network beyond 127.0.0.1. Written before the route exists (tester,
//! 2026-12-12).
#![forbid(unsafe_code)]

#[path = "../engine/support/mod.rs"]
mod support;

#[path = "../engine/support/schedule.rs"]
mod schedule;

#[path = "support/server.rs"]
mod server;

use std::path::Path;
use std::sync::Arc;

use am_api::ScheduleDto;
use am_domain::Clock;
use am_engine::scheduler::ScheduleSpec;
use am_server::{AppState, FixtureRoute, bind, router_with_fixture, serve_router};
use am_store::Store;
use am_testkit::FakeClock;
use schedule::*;
use server::{TOKEN_HEADER, envelope, raw, req};
use support::*;

const SCHEDULES: &str = "/api/v1/schedules";

/// A server on 127.0.0.1 with the project database `db` open.
async fn serve(db: &Path) -> (AppState, u16) {
    let (listener, port) = bind(0).await.unwrap();
    let state = AppState::builder(port)
        .clock(FakeClock::at(MONDAY) as Arc<dyn Clock>)
        .project_db(db.to_path_buf())
        .build();
    let router = router_with_fixture(state.clone(), FixtureRoute::new());
    tokio::spawn(async move {
        let _ = serve_router(listener, router, std::future::pending()).await;
    });
    (state, port)
}

async fn send(port: u16, method: &str, path: &str, token: &str) -> server::Resp {
    let h = vec![
        ("Host", format!("127.0.0.1:{port}")),
        (TOKEN_HEADER, token.to_string()),
    ];
    raw(port, req(method, path, &h, "")).await
}

/// The fixture's trigger and a second one in another zone, synced by the
/// loop (one resumed, one left paused) on a copy opened once.
async fn synced(cli: &Cli) -> std::path::PathBuf {
    let root = cli.copy_of("scheduled");
    cli.open_once(&root);
    let db = cli.db(&root);
    let store = Arc::new(Store::open(&db).unwrap());
    let clock = FakeClock::at(MONDAY);
    let config = Config::valid(vec![
        spec("hello", 0, TUESDAY_8),
        ScheduleSpec {
            timezone: "Asia/Kolkata".into(),
            ..spec("hello", 1, "30 9 * * 1-5")
        },
    ]);
    let mut l = schedule_loop(&store, &clock, FakeDriver::new(&db), &config);
    tick(&mut l).await;
    resume_trigger(&store, &entry(&db, "hello", 0).id, MONDAY);
    root
}

/// Verify (5): the route's entries equal the core's list, field by field,
/// and every entry's id, words, state, next fire and resume words are in
/// `agentic schedules list`'s output.
#[tokio::test]
async fn the_schedules_route_returns_the_same_entries_and_words_as_the_cli_list() {
    let cli = cli();
    let root = synced(&cli).await;
    let db = cli.db(&root);
    let (state, port) = serve(&db).await;
    let token = state.cli_token().expose().to_string();

    let r = send(port, "GET", SCHEDULES, &token).await;
    assert_eq!(r.status, 200, "{}", r.text());
    assert!(r.body.contains("\"nextFire\""), "camelCase: {}", r.body);
    let got: Vec<ScheduleDto> = serde_json::from_str(&r.body).unwrap();
    let core = schedule_entries(&db);
    assert_eq!(got.len(), core.len());
    assert_eq!(got.len(), 2);
    for (dto, e) in got.iter().zip(&core) {
        assert_eq!(dto.id, e.id);
        assert_eq!(dto.workflow, e.workflow);
        assert_eq!(dto.index, e.index);
        assert_eq!(dto.cron, e.cron);
        assert_eq!(dto.timezone, e.timezone);
        assert_eq!(dto.words, e.words);
        assert_eq!(dto.state, e.state);
        assert_eq!(dto.next_fire, e.next_fire);
        assert_eq!(dto.last_fired, e.last_fired);
        assert_eq!(dto.resume, e.resume);
    }
    assert_eq!(got[0].words, TUESDAY_WORDS);
    assert_eq!(got[0].state, "active");
    assert_eq!(got[1].state, "paused:owner");

    let argv = vec![
        "list".to_string(),
        "--project".to_string(),
        root.to_string_lossy().into_owned(),
    ];
    let (mut out, mut err) = (Vec::new(), Vec::new());
    let code = am_app::cli::schedules(&argv, &cli.places, &mut out, &mut err);
    let out = String::from_utf8(out).unwrap();
    assert_eq!(code, 0, "{out}\n{}", String::from_utf8_lossy(&err));
    for dto in &got {
        assert!(out.contains(&dto.id), "{out}");
        assert!(out.contains(&dto.words), "{out}");
        assert!(out.contains(dto.next_fire.as_deref().unwrap()), "{out}");
        if let Some(resume) = &dto.resume {
            assert!(out.contains(resume), "{out}");
        }
    }
}

/// The route only reads: POST, PUT and DELETE are 405 and the entries are
/// unchanged; with no project open it answers `no-project`.
#[tokio::test]
async fn the_schedules_route_only_reads() {
    let cli = cli();
    let root = synced(&cli).await;
    let db = cli.db(&root);
    let before = schedule_entries(&db);
    let (state, port) = serve(&db).await;
    let token = state.cli_token().expose().to_string();
    for m in ["POST", "PUT", "DELETE"] {
        envelope(
            &send(port, m, SCHEDULES, &token).await,
            405,
            "method-not-allowed",
        );
    }
    assert_eq!(
        schedule_entries(&db)
            .iter()
            .map(|e| (&e.id, &e.state))
            .collect::<Vec<_>>(),
        before.iter().map(|e| (&e.id, &e.state)).collect::<Vec<_>>()
    );

    let (listener, port) = bind(0).await.unwrap();
    let state = AppState::builder(port).build();
    let router = router_with_fixture(state.clone(), FixtureRoute::new());
    tokio::spawn(async move {
        let _ = serve_router(listener, router, std::future::pending()).await;
    });
    let token = state.cli_token().expose().to_string();
    envelope(
        &send(port, "GET", SCHEDULES, &token).await,
        409,
        "no-project",
    );
}
