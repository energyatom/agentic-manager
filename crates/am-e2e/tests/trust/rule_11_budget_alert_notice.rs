//! Trust test, RULE-11 (epic 4 story 3; AD-9, AD-10, AD-28; plan matrix
//! row "80% notice"; owner-approved notice rebuild): a reservation that
//! crosses 80% of a cap records its `budget_alerts` row and, in the same
//! transaction, raises one `budget_alert` notice (System actor; audited
//! `notice.raised`). One notice per (scope, key, period): later calls of
//! the same period raise none, the next period raises its own. The title
//! and body are the app's words with the amounts in the company currency;
//! a config id (the seat, the workflow) is only in the untrusted detail.
//! The notice shows in `agentic status`, `GET /api/v1/notices` and
//! `agentic gate`'s Notices; status prints no separate 80% line.
//!
//! API pinned in `support/budget_ask.rs` (`NOTICE_BUDGET_ALERT`). No
//! network beyond 127.0.0.1. Written before the notice exists (tester,
//! 2026-12-12).
#![forbid(unsafe_code)]

#[path = "../engine/support/mod.rs"]
mod support;

#[path = "support/budget.rs"]
mod budget;

#[path = "support/budget_ask.rs"]
mod budget_ask;

#[path = "support/server.rs"]
mod server;

use std::path::{Path, PathBuf};
use std::sync::Arc;

use am_api::NoticeDto;
use am_app::cli::GateContext;
use am_domain::week::{budget_month, budget_week};
use am_server::{AppState, FixtureRoute, bind, router_with_fixture, serve_router};
use am_store::{CallCaps, NoticeRow, Reader, Store};
use am_testkit::{FakeProjectIdentity, FakeTerminal};
use budget::{NEXT_WEEK, WEEK, no_caps, rig};
use server::{TOKEN_HEADER, raw, req};
use support::{Cli, cli, journal};

/// One call's reservation: 0.1 EUR; the seat's week cap: 1 EUR.
const R: u32 = 100_000;
const CAP: i64 = 1_000_000;

fn seat_week() -> CallCaps {
    CallCaps {
        seat_week: Some(CAP),
        seat_workflows: vec!["wf".into()],
        ..no_caps()
    }
}

fn budget_notices(db: &Path) -> Vec<NoticeRow> {
    Reader::open(db)
        .unwrap()
        .open_notices()
        .unwrap()
        .into_iter()
        .filter(|n| n.kind == am_store::NOTICE_BUDGET_ALERT)
        .collect()
}

/// Eight calls of 0.1 on `seat-a` in `week` (the eighth crosses 80% of 1).
fn spend_to_eighty(r: &budget::Rig, week: &str) {
    let run = r.run("wf", "manual", &["work"]);
    let step = r.begin(&run, "work", "seat-a");
    for _ in 0..8 {
        let call = r.reserve(&step, R, week, seat_week()).unwrap();
        r.settle(&call, None);
    }
    r.finish_step(&step);
    r.finish_run(&run);
}

/// Crossing 80% raises one notice with the app's words and the amounts;
/// the seat id is only in the untrusted detail; audited as the System.
#[test]
fn crossing_eighty_percent_raises_one_budget_alert_notice() {
    assert_eq!(am_store::NOTICE_BUDGET_ALERT, "budget_alert");
    let r = rig();
    let run = r.run("wf", "manual", &["work"]);
    let step = r.begin(&run, "work", "seat-a");
    for _ in 0..7 {
        let call = r.reserve(&step, R, WEEK, seat_week()).unwrap();
        r.settle(&call, None);
    }
    assert!(budget_notices(&r.db).is_empty(), "70%: none yet");

    let call = r.reserve(&step, R, WEEK, seat_week()).unwrap();

    let alerts = r.reader().budget_alerts().unwrap();
    assert_eq!(alerts.len(), 1, "{alerts:#?}");
    let notices = budget_notices(&r.db);
    assert_eq!(notices.len(), 1, "{notices:#?}");
    let n = &notices[0];
    assert_eq!(n.status, "open");
    assert!(n.title.contains("80%"), "{}", n.title);
    let words = format!("{}\n{}", n.title, n.body);
    for needle in ["EUR 0.8", "EUR 1", "seat week", WEEK] {
        assert!(words.contains(needle), "names {needle:?}: {words}");
    }
    assert!(
        !words.contains("seat-a"),
        "a config id only in the detail: {words}"
    );
    assert_eq!(n.detail.label(), format!("notice:{}", n.id));
    assert!(
        am_store::person_words(&n.detail).contains("seat-a"),
        "the detail names the seat"
    );
    let raised = r.actions("notice.raised");
    assert_eq!(raised.len(), 1, "{raised:#?}");
    assert_eq!(raised[0]["target"], n.id.as_str());
    assert_eq!(raised[0]["actor"]["kind"], "system");
    assert_eq!(raised[0]["args"]["kind"], "budget_alert");

    // 90%, 100%: the same period raises no other notice.
    r.settle(&call, None);
    let call = r.reserve(&step, R, WEEK, seat_week()).unwrap();
    r.settle(&call, None);
    assert_eq!(budget_notices(&r.db).len(), 1);
    assert_eq!(r.reader().budget_alerts().unwrap().len(), 1);
    r.finish_step(&step);
    r.finish_run(&run);

    // The next week crosses again: its own notice.
    spend_to_eighty(&r, NEXT_WEEK);
    assert_eq!(budget_notices(&r.db).len(), 2);
    assert_eq!(r.reader().budget_alerts().unwrap().len(), 2);
}

/// Story 5.6 (DR-328; owner, 2026-12-13 and the approved table of
/// 2026-12-21): after a Raise once in the same period, passing 80% of the
/// raised cap raises one more alert and notice, naming the raised cap, and
/// no third; a lower cap later in the period never alerts again.
#[test]
fn eighty_percent_of_a_raised_cap_raises_its_own_notice_once() {
    let r = rig();
    let run = r.run("wf", "manual", &["work"]);
    let step = r.begin(&run, "work", "seat-a");
    let spend = |n: u32| {
        for _ in 0..n {
            let call = r.reserve(&step, R, WEEK, seat_week()).unwrap();
            r.settle(&call, None);
        }
    };
    spend(10);
    assert_eq!(budget_notices(&r.db).len(), 1);
    let (breach, _) = budget::breach_of(r.reserve(&step, R, WEEK, seat_week()));
    let item = r.pause_at(&run, &step, breach);
    r.raise(&item, 2 * CAP).unwrap();

    spend(5);
    assert_eq!(budget_notices(&r.db).len(), 1, "75% of the raised cap");
    spend(1);
    let notices = budget_notices(&r.db);
    assert_eq!(notices.len(), 2, "80% of the raised cap");
    let words: Vec<String> = notices.iter().map(|n| n.body.clone()).collect();
    assert!(
        words
            .iter()
            .any(|w| w.contains("is EUR 2,") && w.contains("EUR 1.6 ")),
        "{words:#?}"
    );
    let caps: Vec<i64> = r
        .reader()
        .budget_alerts()
        .unwrap()
        .iter()
        .map(|a| a.cap_micro)
        .collect();
    assert_eq!(caps, [CAP, 2 * CAP]);

    spend(3);
    assert_eq!(budget_notices(&r.db).len(), 2, "once for this cap");
}

/// Story 5.38 (DR-495): a cap lowered to below one that alerted already
/// raises no alert of its own, though the spend is past 80% of it.
#[test]
fn a_lowered_cap_raises_no_new_alert() {
    let r = rig();
    let run = r.run("wf", "manual", &["work"]);
    let step = r.begin(&run, "work", "seat-a");
    for _ in 0..8 {
        let call = r.reserve(&step, R, WEEK, seat_week()).unwrap();
        r.settle(&call, None);
    }
    assert_eq!(budget_notices(&r.db).len(), 1, "80% of the cap");

    let lower = CallCaps {
        seat_week: Some(CAP * 9 / 10),
        seat_workflows: vec!["wf".into()],
        ..no_caps()
    };
    let call = r.reserve(&step, R, WEEK, lower).unwrap();
    r.settle(&call, None);

    assert_eq!(budget_notices(&r.db).len(), 1, "90% of the lower cap");
    let caps: Vec<i64> = r
        .reader()
        .budget_alerts()
        .unwrap()
        .iter()
        .map(|a| a.cap_micro)
        .collect();
    assert_eq!(caps, [CAP]);
}

/// A refused reservation (a breach) raises no notice; the alert row and
/// its notice are written together or not at all.
#[test]
fn a_breach_raises_no_alert_notice() {
    let r = rig();
    let run = r.run("wf", "manual", &["work"]);
    let step = r.begin(&run, "work", "seat-a");
    let caps = CallCaps {
        seat_week: Some(R as i64 / 2),
        seat_workflows: vec!["wf".into()],
        ..no_caps()
    };
    assert!(r.reserve(&step, R, WEEK, caps).is_err());
    assert!(r.reader().budget_alerts().unwrap().is_empty());
    assert!(budget_notices(&r.db).is_empty());
}

/// This week and month in UTC, Monday weeks (the CLI reads the real
/// clock).
fn now_periods() -> (String, String) {
    let now = jiff::Timestamp::now();
    let tz = jiff::tz::TimeZone::UTC;
    (
        budget_week(now, &tz, jiff::civil::Weekday::Monday).key(),
        budget_month(now, &tz),
    )
}

/// A copy of `hand-offs` opened once whose store holds an 80% notice of
/// this week: the root, the db and the notice.
fn noticed(cli: &Cli) -> (PathBuf, PathBuf, NoticeRow) {
    let root = cli.copy_of("hand-offs");
    cli.open_once(&root);
    let db = cli.db(&root);
    let (week, _) = now_periods();
    {
        let r = budget::Rig {
            dir: tempfile::tempdir().unwrap(),
            db: db.clone(),
            store: Store::open(&db).unwrap(),
        };
        spend_to_eighty(&r, &week);
    }
    let notices = budget_notices(&db);
    assert_eq!(notices.len(), 1, "{notices:#?}");
    let n = notices[0].clone();
    (root, db, n)
}

/// `agentic status` lists the notice (`agentic: notice <id>: <title>`)
/// and prints no separate 80% line.
#[test]
fn status_shows_the_notice_and_no_eighty_percent_line() {
    let cli = cli();
    let (root, _db, n) = noticed(&cli);
    let ran = cli.status(&root);
    assert_eq!(ran.code, 0, "{}", ran.all());
    let line = format!("agentic: notice {}: {}", n.id, n.title);
    assert!(
        ran.out.lines().any(|l| l == line),
        "{line:?} in:\n{}",
        ran.out
    );
    assert!(
        !ran.out.contains("agentic: budget at 80%"),
        "the notice line replaces it:\n{}",
        ran.out
    );
}

/// `GET /api/v1/notices` lists it with its kind.
#[tokio::test]
async fn the_notices_route_lists_the_budget_alert() {
    let cli = cli();
    let (_root, db, n) = noticed(&cli);
    let (listener, port) = bind(0).await.unwrap();
    let state = AppState::builder(port).project_db(db.clone()).build();
    let router = router_with_fixture(state.clone(), FixtureRoute::new());
    tokio::spawn(async move {
        let _ = serve_router(listener, router, std::future::pending()).await;
    });
    let token = state.cli_token().expose().to_string();
    let h = vec![("Host", format!("127.0.0.1:{port}")), (TOKEN_HEADER, token)];
    let r = raw(port, req("GET", "/api/v1/notices", &h, "")).await;
    assert_eq!(r.status, 200, "{}", r.text());
    let got: Vec<NoticeDto> = serde_json::from_str(&r.body).unwrap();
    let one = got.iter().find(|d| d.id == n.id).expect("listed");
    assert_eq!(one.kind, "budget_alert");
    assert_eq!(one.title, n.title);
}

/// `agentic gate` shows it in its Notices section and decides nothing.
#[tokio::test]
async fn agentic_gate_shows_the_budget_alert_notice() {
    let cli = cli();
    let (root, db, n) = noticed(&cli);
    let before = journal(&db).audit;
    let term = FakeTerminal::new();
    let providers: support::Providers = Arc::new(|_| Err("no model in this test".to_string()));
    let ctx = GateContext {
        places: cli.places.clone(),
        identity: Arc::new(FakeProjectIdentity::new("Test Mac")),
        terminal: Box::new(term.clone()),
        providers: am_app::cli::fixed(providers),
        clock: am_testkit::FakeClock::at(support::CLOCK),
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
    assert!(shown.contains(&n.title), "{shown}");
    assert_eq!(budget_notices(&db).len(), 1);
    assert_eq!(journal(&db).audit, before, "the gate wrote nothing");
}
