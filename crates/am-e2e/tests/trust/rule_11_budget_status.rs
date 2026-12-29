//! Trust test, RULE-11 (epic 4 story 2; AD-9 "meters and caps from the same
//! numbers", AD-14; plan matrix row "Status/API" and the acceptance's line
//! formats): `agentic status` prints one line per cap,
//! `agentic: cap <scope words>[ <key>] <period>: <CUR> <units(settled+reserved)> of <units(cap)> (settled <units> + reserved <units>)`,
//! and (story 4.3) each 80% alert as its notice's line,
//! `agentic: notice <id>: <title>` (the separate 80% line is gone);
//! `GET /api/v1/budgets` (CLI class, read) returns the same numbers as
//! `am_api::BudgetsDto { caps, alerts }` in camelCase, read from
//! `Reader::budget_lines` over the ledger. A config that does not load
//! prints `agentic: caps: cannot read the project's config: <why>` (exit
//! 0); a server with no budget source refuses the route in words.
//!
//! API (besides `support/budget.rs`):
//!
//! ```text
//! GET /api/v1/budgets -> 200 am_api::BudgetsDto           (RouteClass::CliClass, read)
//! am_api::BudgetsDto { caps: Vec<BudgetLineDto>, alerts: Vec<BudgetAlertDto> }
//! am_api::BudgetLineDto { scope, key, period, currency: String, settled_micro, reserved_micro,
//!     cap_micro: i64 }                      // camelCase: settledMicro, reservedMicro, capMicro
//! am_api::BudgetAlertDto { scope, key, period, currency: String, spend_micro, cap_micro: i64,
//!     created_at: String }                  // camelCase: spendMicro, capMicro, createdAt
//! am_server::BudgetSource: Send + Sync {
//!     fn budgets(&self) -> Result<(Budgets, String /*currency*/, String /*week*/, String /*month*/), String>; }
//! AppStateBuilder::budget_source(Arc<dyn BudgetSource>)
//! ```
//!
//! The project is a copy of `fixtures/projects/hand-offs` with caps added;
//! its ledger rows are written through the writer in this week (the CLI
//! reads the real clock). No network beyond 127.0.0.1. Written before the
//! API exists (tester, 2026-12-12).
#![forbid(unsafe_code)]

#[path = "../engine/support/mod.rs"]
mod support;

#[path = "support/budget.rs"]
mod budget;

#[path = "support/server.rs"]
mod server;

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use am_api::BudgetsDto;
use am_domain::money::units;
use am_domain::week::{budget_month, budget_week};
use am_server::{AppState, BudgetSource, FixtureRoute, bind, router_with_fixture, serve_router};
use am_store::{Budgets, SeatCaps, Store, StoreError, WorkflowCaps};
use server::{TOKEN_HEADER, raw, req};
use support::{Cli, cli};

const BUDGETS: &str = "/api/v1/budgets";

/// This week and month in UTC (the fixture's company time), Monday weeks.
fn now_periods() -> (String, String) {
    let now = jiff::Timestamp::now();
    let tz = jiff::tz::TimeZone::UTC;
    (
        budget_week(now, &tz, jiff::civil::Weekday::Monday).key(),
        budget_month(now, &tz),
    )
}

/// The caps the copy's config declares, as the app builds them.
fn declared() -> Budgets {
    Budgets {
        company_week: Some(600_000_000),
        workflows: BTreeMap::from([(
            "relay".to_string(),
            WorkflowCaps {
                per_run: None,
                scheduled_per_run: None,
                per_week: Some(50_000_000),
                per_month: Some(100_000_000),
                ..Default::default()
            },
        )]),
        seats: BTreeMap::from([(
            "first".to_string(),
            SeatCaps {
                per_run: None,
                per_week: Some(3_000_000),
                per_month: None,
                workflows: vec!["relay".into(), "capped".into()],
                ..Default::default()
            },
        )]),
        chain: None,
    }
}

fn append(root: &Path, rel: &str, text: &str) {
    let path = root.join(rel);
    let mut s = std::fs::read_to_string(&path).unwrap();
    s.push_str(text);
    std::fs::write(&path, s).unwrap();
}

fn replace(root: &Path, rel: &str, from: &str, to: &str) {
    let path = root.join(rel);
    let s = std::fs::read_to_string(&path).unwrap();
    assert!(s.contains(from), "{rel} holds {from:?}");
    std::fs::write(&path, s.replacen(from, to, 1)).unwrap();
}

/// A copy of `hand-offs` with a company week cap (600), `relay`'s week and
/// month caps (50, 100) and the seat `first`'s week cap (3), opened once,
/// with one run of `relay` whose step on `first` spent 1.5 settled and holds
/// 1 reserved in this week (the second reservation crossing 80% of the
/// seat's week cap).
fn capped_project(cli: &Cli) -> (PathBuf, PathBuf) {
    let root = cli.copy_of("hand-offs");
    append(&root, "company.yaml", "budget:\n  per_week: 600\n");
    replace(
        &root,
        "workflows/relay.yaml",
        "steps:\n",
        "caps:\n  per_week: 50\n  per_month: 100\nsteps:\n",
    );
    replace(
        &root,
        "seats/first.md",
        "model:\n",
        "budget:\n  per_week: 3\nmodel:\n",
    );
    cli.open_once(&root);
    let db = cli.db(&root);
    let store = Store::open(&db).unwrap();
    let (week, month) = now_periods();
    let r = budget::Rig {
        dir: tempfile::tempdir().unwrap(),
        db: db.clone(),
        store,
    };
    let run = r.run("relay", "manual", &["draft"]);
    let step = r.begin(&run, "draft", "first");
    let caps = || declared().call_caps("relay", "first", month.clone());
    let first = r.reserve(&step, 2_000_000, &week, caps()).unwrap();
    r.settle(&first, Some(1_500_000));
    r.reserve(&step, 1_000_000, &week, caps())
        .unwrap_or_else(|e: StoreError| panic!("the second reservation fits: {e}"));
    drop(r);
    (root, db)
}

/// The expected cap line of one scope.
fn cap_line(words_key: &str, period: &str, settled: i64, reserved: i64, cap: i64) -> String {
    format!(
        "agentic: cap {words_key} {period}: EUR {} of {} (settled {} + reserved {})",
        units(settled + reserved),
        units(cap),
        units(settled),
        units(reserved)
    )
}

#[test]
fn units_are_trimmed_decimals() {
    assert_eq!(units(0), "0");
    assert_eq!(units(1_500_000), "1.5");
    assert_eq!(units(600_000_000), "600");
    assert_eq!(units(1), "0.000001");
    let utc = jiff::tz::TimeZone::UTC;
    let at: jiff::Timestamp = "2026-11-30T23:59:59Z".parse().unwrap();
    assert_eq!(budget_month(at, &utc), "2026-11");
    let kolkata = jiff::tz::TimeZone::get("Asia/Kolkata").unwrap();
    assert_eq!(budget_month(at, &kolkata), "2026-12", "company time");
}

/// `agentic status` prints a line per cap with settled and reserved, in the
/// company currency, and the 80% alert's notice line; exit 0.
#[test]
fn status_prints_each_cap_and_each_alert_from_the_ledger() {
    let cli = cli();
    let (root, _db) = capped_project(&cli);
    let (week, month) = now_periods();

    let ran = cli.status(&root);

    assert_eq!(ran.code, 0, "{}", ran.all());
    let expected = [
        cap_line("company week", &week, 1_500_000, 1_000_000, 600_000_000),
        cap_line(
            "workflow week relay",
            &week,
            1_500_000,
            1_000_000,
            50_000_000,
        ),
        cap_line(
            "workflow month relay",
            &month,
            1_500_000,
            1_000_000,
            100_000_000,
        ),
        cap_line("seat week first", &week, 1_500_000, 1_000_000, 3_000_000),
    ];
    for line in &expected {
        assert!(
            ran.out.lines().any(|l| l == line),
            "status prints {line:?}:\n{}",
            ran.out
        );
    }
    // Story 4.3: the 80% alert is a notice, shown by its notice line
    // (`agentic: notice <id>: <title>`); no separate 80% line.
    assert!(!ran.out.contains("agentic: budget at 80%"), "{}", ran.out);
    let notices: Vec<&str> = ran
        .out
        .lines()
        .filter(|l| l.starts_with("agentic: notice ") && l.contains("80%"))
        .collect();
    assert_eq!(notices.len(), 1, "{}", ran.out);
}

/// A config that does not load: the cap section says so in one line, the
/// rest of `status` still prints, exit 0.
#[test]
fn status_says_when_the_config_cannot_be_read() {
    let cli = cli();
    let (root, _db) = capped_project(&cli);
    std::fs::write(root.join("workflows/relay.yaml"), "steps: [\n").unwrap();

    let ran = cli.status(&root);

    assert_eq!(ran.code, 0, "{}", ran.all());
    assert!(
        ran.all()
            .lines()
            .any(|l| l.starts_with("agentic: caps: cannot read the project's config: ")),
        "{}",
        ran.all()
    );
    assert!(
        !ran.out.contains("agentic: cap company week"),
        "{}",
        ran.out
    );
}

struct Fixed(Budgets, String, String);

impl BudgetSource for Fixed {
    fn budgets(&self) -> Result<(Budgets, String, String, String), String> {
        Ok((self.0.clone(), "EUR".into(), self.1.clone(), self.2.clone()))
    }
}

async fn serve(db: &Path, source: Option<Arc<dyn BudgetSource>>) -> (AppState, u16) {
    let (listener, port) = bind(0).await.unwrap();
    let mut builder = AppState::builder(port).project_db(db.to_path_buf());
    if let Some(source) = source {
        builder = builder.budget_source(source);
    }
    let state = builder.build();
    let router = router_with_fixture(state.clone(), FixtureRoute::new());
    tokio::spawn(async move {
        let _ = serve_router(listener, router, std::future::pending()).await;
    });
    (state, port)
}

async fn get(port: u16, token: &str) -> server::Resp {
    let h = vec![
        ("Host", format!("127.0.0.1:{port}")),
        (TOKEN_HEADER, token.to_string()),
    ];
    raw(port, req("GET", BUDGETS, &h, "")).await
}

/// The route returns `Reader::budget_lines` and `budget_alerts` exactly,
/// and the same numbers `agentic status` prints.
#[tokio::test]
async fn the_budgets_route_agrees_with_the_ledger_and_the_status_lines() {
    let cli = cli();
    let (root, db) = capped_project(&cli);
    let (week, month) = now_periods();
    let source: Arc<dyn BudgetSource> = Arc::new(Fixed(declared(), week.clone(), month.clone()));
    let (state, port) = serve(&db, Some(source)).await;
    let token = state.cli_token().expose().to_string();

    let r = get(port, &token).await;

    assert_eq!(r.status, 200, "{}", r.text());
    for field in [
        "\"settledMicro\"",
        "\"reservedMicro\"",
        "\"capMicro\"",
        "\"spendMicro\"",
    ] {
        assert!(r.body.contains(field), "camelCase {field}: {}", r.body);
    }
    let got: BudgetsDto = serde_json::from_str(&r.body).unwrap();
    let reader = am_store::Reader::open(&db).unwrap();
    let lines = reader
        .budget_lines(&declared(), "EUR", &week, &month)
        .unwrap();
    assert_eq!(got.caps.len(), lines.len(), "{:#?}", got.caps);
    assert_eq!(lines.len(), 4, "{lines:#?}");
    for (dto, line) in got.caps.iter().zip(&lines) {
        assert_eq!(dto.scope, line.scope.as_str());
        assert_eq!(dto.key, line.key);
        assert_eq!(dto.period, line.period);
        assert_eq!(dto.currency, line.currency);
        assert_eq!(dto.settled_micro, line.settled_micro);
        assert_eq!(dto.reserved_micro, line.reserved_micro);
        assert_eq!(dto.cap_micro, line.cap_micro);
        assert_eq!(
            (dto.settled_micro, dto.reserved_micro),
            (1_500_000, 1_000_000)
        );
    }
    let alerts = reader.budget_alerts().unwrap();
    assert_eq!(got.alerts.len(), alerts.len());
    assert_eq!(got.alerts.len(), 1);
    let a = &got.alerts[0];
    assert_eq!(a.scope, "seat_week");
    assert_eq!(
        (a.key.as_str(), a.period.as_str()),
        ("first", week.as_str())
    );
    assert_eq!((a.spend_micro, a.cap_micro), (2_500_000, 3_000_000));
    assert_eq!(a.created_at, alerts[0].created_at);

    let status = cli.status(&root);
    for line in &lines {
        let words = line.scope.words();
        let head = if line.key.is_empty() {
            format!("agentic: cap {words} {}: ", line.period)
        } else {
            format!("agentic: cap {words} {} {}: ", line.key, line.period)
        };
        let want = format!(
            "{head}EUR {} of {} (settled {} + reserved {})",
            units(line.settled_micro + line.reserved_micro),
            units(line.cap_micro),
            units(line.settled_micro),
            units(line.reserved_micro)
        );
        assert!(
            status.out.lines().any(|l| l == want),
            "the CLI prints the route's numbers: {want:?}\n{}",
            status.out
        );
    }
}

/// The project's own source at a fixed instant, as the app's `ProjectBudgets` builds it.
struct AtInstant(PathBuf, jiff::Timestamp);

impl BudgetSource for AtInstant {
    fn budgets(&self) -> Result<(Budgets, String, String, String), String> {
        am_app::budgets::project_budgets(&self.0, self.1)
    }
}

/// Story 5.2 (owner check on PR 250, question 9): the route names the budget
/// week the server is in, so the page picks its `seat_week` line by that
/// name and never guesses a Monday. The company's week starts on a Wednesday
/// and its timezone is ahead of UTC: at 2026-12-22T20:00Z it is already
/// Wednesday 2026-12-23 01:30 in Kolkata, so the week began 2026-12-23
/// (UTC's Wednesday-week would say 2026-12-16, a Monday guess 2026-12-21).
#[tokio::test]
async fn the_budgets_route_names_the_current_week_in_company_time() {
    let cli = cli();
    let (root, db) = capped_project(&cli);
    replace(
        &root,
        "company.yaml",
        "timezone: UTC\n",
        "timezone: Asia/Kolkata\nweek_start: wednesday\n",
    );
    let at: jiff::Timestamp = "2026-12-22T20:00:00Z".parse().unwrap();
    let source: Arc<dyn BudgetSource> = Arc::new(AtInstant(root, at));
    let (state, port) = serve(&db, Some(source)).await;
    let token = state.cli_token().expose().to_string();

    let r = get(port, &token).await;

    assert_eq!(r.status, 200, "{}", r.text());
    assert!(
        r.body.contains("\"week\":\"2026-12-23\""),
        "camelCase week: {}",
        r.body
    );
    let got: BudgetsDto = serde_json::from_str(&r.body).unwrap();
    assert_eq!(got.week, "2026-12-23");
}

/// Without a budget source the route refuses in words; it only reads.
#[tokio::test]
async fn the_budgets_route_refuses_without_a_source_and_only_reads() {
    let cli = cli();
    let (_root, db) = capped_project(&cli);
    let (state, port) = serve(&db, None).await;
    let token = state.cli_token().expose().to_string();
    let r = get(port, &token).await;
    assert!(r.status >= 400, "{} {}", r.status, r.text());
    assert!(!r.body.trim().is_empty(), "refused in words");

    let (week, month) = now_periods();
    let source: Arc<dyn BudgetSource> = Arc::new(Fixed(declared(), week, month));
    let (state, port) = serve(&db, Some(source)).await;
    let token = state.cli_token().expose().to_string();
    for m in ["POST", "PUT", "DELETE"] {
        let h = vec![
            ("Host", format!("127.0.0.1:{port}")),
            (TOKEN_HEADER, token.clone()),
        ];
        let r = raw(port, req(m, BUDGETS, &h, "")).await;
        assert_eq!(r.status, 405, "{m}: {}", r.text());
    }
}
