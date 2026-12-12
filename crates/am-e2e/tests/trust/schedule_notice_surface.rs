//! Trust test, epic 4 story 1, Q8 addendum (owner, 2026-12-12; ticket
//! verify (11); AD-10, AD-14, AD-15, AD-17, AD-28): where a person reads a
//! config-invalid notice, read only, with no new action anywhere:
//!
//! - `GET /api/v1/notices` (CLI class, a read): the open notices, newest
//!   first, as `Vec<am_api::NoticeDto>` in camelCase; the untrusted detail
//!   passes through redaction and is marked untrusted; POST, PUT and DELETE
//!   are 405; no CLI token is refused; a dismissed notice is not listed;
//! - `agentic status`: a line per open notice (its title), even with no run;
//! - `agentic gate`: a read-only "Notices" section in its listing (title
//!   and detail), which decides nothing about it.
//!
//! API pinned here (besides `../engine/schedule_notice.rs`'s):
//!
//! ```text
//! GET /api/v1/notices -> 200 Vec<am_api::NoticeDto>      (RouteClass::CliClass, read)
//! am_api::NoticeDto { id, kind, title, body, detail: String, detail_untrusted: bool /* true */,
//!                     created_at: String }   // Debug, Clone, PartialEq, Serialize, Deserialize;
//!                                            // serde camelCase: detailUntrusted, createdAt
//! am_app::cli::status(..): `agentic status` prints each open notice's title, runs or none
//! am_app::cli::gate(..):   prints a `Notices` section (title, detail) on its terminal; no action
//! ```
//!
//! No network beyond 127.0.0.1. Written before the notice exists (tester,
//! 2026-12-12).
#![forbid(unsafe_code)]

#[path = "../engine/support/mod.rs"]
mod support;

#[path = "../engine/support/schedule.rs"]
mod schedule;

#[path = "support/server.rs"]
mod server;

use std::path::{Path, PathBuf};
use std::sync::Arc;

use am_api::NoticeDto;
use am_app::cli::GateContext;
use am_domain::Clock;
use am_server::{AppState, FixtureRoute, bind, router_with_fixture, serve_router};
use am_store::{Reader, Store, WriteCommand};
use am_testkit::{FakeClock, FakeProjectIdentity, FakeTerminal};
use schedule::*;
use server::{TOKEN_HEADER, envelope, raw, req};
use support::*;

const NOTICES: &str = "/api/v1/notices";
const CANARY: &str = "canary-notice-3f9a61c2e07d4b58";

/// The finding the broken config gives, with a registered canary in it.
fn finding() -> String {
    format!("unknown seat 'nobody-here' {CANARY}")
}

/// A copy of the scheduled fixture opened once, whose one trigger was
/// synced and then paused by a config that does not load: its root and
/// the notice's title.
async fn noticed(cli: &Cli) -> (PathBuf, String) {
    am_domain::redaction::register(CANARY);
    let root = cli.copy_of("scheduled");
    cli.open_once(&root);
    let db = cli.db(&root);
    {
        let store = Arc::new(Store::open(&db).unwrap());
        let clock = FakeClock::at(MONDAY);
        let config = Config::valid(vec![spec("hello", 0, TUESDAY_8)]);
        let mut l = schedule_loop(&store, &clock, FakeDriver::new(&db), &config);
        tick(&mut l).await;
        config.set(invalid("workflows/hello.yaml", &finding()));
        tick(&mut l).await;
    }
    let open = Reader::open(&db).unwrap().open_notices().unwrap();
    assert_eq!(open.len(), 1, "{open:#?}");
    (root, open[0].title.clone())
}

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

async fn send(port: u16, method: &str, token: Option<&str>) -> server::Resp {
    let mut h = vec![("Host", format!("127.0.0.1:{port}"))];
    if let Some(t) = token {
        h.push((TOKEN_HEADER, t.to_string()));
    }
    raw(port, req(method, NOTICES, &h, "")).await
}

/// The route lists the open notice with its words, the detail marked
/// untrusted and redacted; it only reads; no token is refused; once the
/// owner dismissed it, it is no longer listed.
#[tokio::test]
async fn the_notices_route_lists_open_notices_redacted_and_marked_untrusted() {
    let cli = cli();
    let (root, title) = noticed(&cli).await;
    let db = cli.db(&root);
    let (state, port) = serve(&db).await;
    let token = state.cli_token().expose().to_string();

    let r = send(port, "GET", Some(&token)).await;
    assert_eq!(r.status, 200, "{}", r.text());
    assert!(
        r.body.contains("\"detailUntrusted\":true") && r.body.contains("\"createdAt\""),
        "camelCase, marked untrusted: {}",
        r.body
    );
    assert!(!r.body.contains(CANARY), "redacted: {}", r.body);
    assert!(r.body.contains(am_domain::redaction::MARKER), "{}", r.body);
    let got: Vec<NoticeDto> = serde_json::from_str(&r.body).unwrap();
    assert_eq!(got.len(), 1);
    let stored = &Reader::open(&db).unwrap().open_notices().unwrap()[0];
    assert_eq!(got[0].id, stored.id);
    assert_eq!(got[0].kind, "config_invalid");
    assert_eq!(got[0].title, title);
    assert_eq!(got[0].body, stored.body);
    assert!(got[0].detail_untrusted);
    assert!(got[0].detail.contains("nobody-here"), "{}", got[0].detail);

    for m in ["POST", "PUT", "DELETE"] {
        envelope(
            &send(port, m, Some(&token)).await,
            405,
            "method-not-allowed",
        );
    }
    let none = send(port, "GET", None).await;
    assert!(
        none.status == 401 || none.status == 403,
        "no CLI token is refused: {}",
        none.text()
    );
    assert!(!none.body.contains("nobody-here"));

    Store::open(&db)
        .unwrap()
        .writer()
        .exec(
            owner(),
            WriteCommand::DismissNotice {
                notice_id: stored.id.clone(),
            },
        )
        .unwrap();
    let r = send(port, "GET", Some(&token)).await;
    assert_eq!(r.status, 200, "{}", r.text());
    let got: Vec<NoticeDto> = serde_json::from_str(&r.body).unwrap();
    assert!(got.is_empty(), "a dismissed notice is not listed: {got:#?}");
}

/// `agentic status` shows the open notice's title, though no run exists.
#[tokio::test]
async fn agentic_status_shows_each_open_notice() {
    let cli = cli();
    let (root, title) = noticed(&cli).await;
    let ran = cli.status(&root);
    assert_eq!(ran.code, 0, "{}", ran.all());
    assert!(ran.out.contains(&title), "{}", ran.all());
    assert!(!ran.all().contains(CANARY), "{}", ran.all());
}

/// `agentic gate` shows a read-only Notices section (title and detail)
/// and decides nothing about it: the notice stays open, nothing audited.
#[tokio::test]
async fn agentic_gate_lists_notices_read_only() {
    let cli = cli();
    let (root, title) = noticed(&cli).await;
    let db = cli.db(&root);
    let before = journal(&db).audit;
    let term = FakeTerminal::new();
    let providers: Providers = Arc::new(|_| Err("no model in this test".to_string()));
    let ctx = GateContext {
        places: cli.places.clone(),
        identity: Arc::new(FakeProjectIdentity::new("Test Mac")),
        terminal: Box::new(term.clone()),
        providers: am_app::cli::fixed(providers),
        clock: FakeClock::at(MONDAY),
        limits: am_engine::limits::ExecLimits::new(),
        raw_stream: None,
    };
    let argv = vec!["--project".to_string(), root.to_string_lossy().into_owned()];
    let (mut out, mut err) = (Vec::new(), Vec::new());
    let code = am_app::cli::gate(&argv, ctx, &mut out, &mut err).await;
    let shown = format!(
        "{}\n{}\n{}",
        term.shown(),
        String::from_utf8_lossy(&out),
        String::from_utf8_lossy(&err)
    );
    assert_eq!(code, 0, "{shown}");
    assert!(shown.contains("Notices"), "{shown}");
    assert!(shown.contains(&title), "{shown}");
    assert!(shown.contains("nobody-here"), "the detail: {shown}");
    assert_eq!(Reader::open(&db).unwrap().open_notices().unwrap().len(), 1);
    assert_eq!(journal(&db).audit, before, "the gate wrote nothing");
}
