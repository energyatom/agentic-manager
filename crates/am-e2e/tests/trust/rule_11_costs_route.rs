//! Trust test, RULE-11 (epic org-seats-ui story 6; AD-9, AD-14): what the
//! toolbar's cost meter and the Costs view read.
//!
//! - `GET /api/v1/budgets` names the company week's spend with or without a
//!   company cap, from the writer's own sums (the Assistant's calls count),
//!   and the open Budget ask that stops the company this week.
//! - `GET /api/v1/costs` (CLI class, a read) gives the settled spend by
//!   seat, team, week and run, and what is reserved apart: the numbers
//!   `agentic status` prints.
//!
//! No network beyond 127.0.0.1. Written before the API exists.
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

use am_api::{BudgetsDto, CostsDto, SpendDto};
use am_domain::money::units;
use am_domain::week::{budget_month, budget_week};
use am_server::{AppState, BudgetSource, FixtureRoute, bind, router_with_fixture, serve_router};
use am_store::{Budgets, CallCaps, Store, WriteCommand, new_id};
use budget::{EARLY_WEEK, breach_of, eur, no_caps, per_token};
use server::{TOKEN_HEADER, raw, req};
use support::{Cli, cli};

const CAP: i64 = 4_000_000;

fn now_periods() -> (String, String) {
    let now = jiff::Timestamp::now();
    let tz = jiff::tz::TimeZone::UTC;
    (
        budget_week(now, &tz, jiff::civil::Weekday::Monday).key(),
        budget_month(now, &tz),
    )
}

struct Fixed(Budgets, String, String);

impl BudgetSource for Fixed {
    fn budgets(&self) -> Result<(Budgets, String, String, String), String> {
        Ok((self.0.clone(), "EUR".into(), self.1.clone(), self.2.clone()))
    }
}

/// `path` as the CLI token reads it, over the store at `db`.
async fn get(db: &Path, cap: Option<i64>, path: &str) -> server::Resp {
    let (listener, port) = bind(0).await.unwrap();
    let (week, month) = now_periods();
    let budgets = Budgets {
        company_week: cap,
        ..Default::default()
    };
    let state = AppState::builder(port)
        .project_db(db.to_path_buf())
        .budget_source(Arc::new(Fixed(budgets, week, month)))
        .build();
    let router = router_with_fixture(state.clone(), FixtureRoute::new());
    tokio::spawn(async move {
        let _ = serve_router(listener, router, std::future::pending()).await;
    });
    let token = state.cli_token().expose().to_string();
    let h = vec![("Host", format!("127.0.0.1:{port}")), (TOKEN_HEADER, token)];
    raw(port, req("GET", path, &h, "")).await
}

async fn budgets(db: &Path, cap: Option<i64>) -> BudgetsDto {
    let r = get(db, cap, "/api/v1/budgets").await;
    assert_eq!(r.status, 200, "{}", r.text());
    serde_json::from_str(&r.body).unwrap()
}

async fn costs(db: &Path) -> CostsDto {
    let r = get(db, None, "/api/v1/costs").await;
    assert_eq!(r.status, 200, "{}", r.text());
    serde_json::from_str(&r.body).unwrap()
}

/// A copy of `hand-offs`, opened once, and the rig over its store.
fn project(cli: &Cli) -> (PathBuf, budget::Rig) {
    let root = cli.copy_of("hand-offs");
    cli.open_once(&root);
    let db = cli.db(&root);
    let r = budget::Rig {
        dir: tempfile::tempdir().unwrap(),
        store: Store::open(&db).unwrap(),
        db,
    };
    (root, r)
}

/// An open Assistant call of `micro` in `week`.
fn assistant(r: &budget::Rig, micro: u32, week: &str, month: &str) {
    r.exec(WriteCommand::ReserveAssistantCall {
        call_id: new_id(),
        price: per_token(),
        rate: eur(),
        counted_input_tokens: 0,
        max_output_tokens: micro,
        week: week.into(),
        month: month.into(),
        call_cap: None,
        company_week: None,
    })
    .unwrap();
}

#[tokio::test]
async fn the_company_week_is_the_writers_sum_with_or_without_a_cap() {
    let cli = cli();
    let (_root, r) = project(&cli);
    let (week, month) = now_periods();
    let run = r.run("relay", "manual", &["draft"]);
    let step = r.begin(&run, "draft", "first");
    let call = r.reserve(&step, 2_000_000, &week, no_caps()).unwrap();
    r.settle(&call, Some(1_500_000));
    r.reserve(&step, 1_000_000, &week, no_caps()).unwrap();
    r.reserve(&step, 700_000, EARLY_WEEK, no_caps()).unwrap();
    assistant(&r, 250_000, &week, &month);

    for cap in [None, Some(CAP)] {
        let got = budgets(&r.db, cap).await;
        let c = got.company_week;
        assert_eq!(c.currency, "EUR");
        assert_eq!((c.settled_micro, c.reserved_micro), (1_500_000, 1_250_000));
        assert_eq!(
            (c.settled_micro_usd, c.reserved_micro_usd),
            (1_500_000, 1_250_000)
        );
        assert_eq!(c.unchecked, 0);
        assert!(got.company_ask.is_none());
        if cap.is_some() {
            let line = &got.caps[0];
            assert_eq!(line.scope, "company_week");
            assert_eq!(
                (line.settled_micro, line.reserved_micro),
                (c.settled_micro, c.reserved_micro)
            );
        }
    }
}

#[tokio::test]
async fn the_open_company_ask_is_named_until_it_is_answered() {
    let cli = cli();
    let (_root, r) = project(&cli);
    let (week, _) = now_periods();
    let run = r.run("relay", "manual", &["draft"]);
    let step = r.begin(&run, "draft", "first");
    let caps = CallCaps {
        company_week: Some(CAP),
        ..no_caps()
    };
    let (breach, _) = breach_of(r.reserve(&step, 5_000_000, &week, caps));
    let item = r.pause_at(&run, &step, breach);

    // Nothing is spent, yet the cap stopped the run.
    let got = budgets(&r.db, Some(CAP)).await;
    let ask = got.company_ask.expect("the open ask");
    assert_eq!(ask.id, item);
    assert_eq!(ask.title, r.item(&item).title);
    assert_eq!(ask.body, r.item(&item).body.words());

    r.leave(&item).unwrap();
    assert!(budgets(&r.db, Some(CAP)).await.company_ask.is_none());
}

/// Review round 1: two runs stopped at the cap, the first ask raised, and
/// a third run stopped at the raised cap: the ask that stands is the
/// third's, not the second's, which the raise has overtaken.
#[tokio::test]
async fn an_ask_a_raise_has_overtaken_does_not_hide_the_one_that_stands() {
    let cli = cli();
    let (_root, r) = project(&cli);
    let (week, _) = now_periods();
    let raised = 2 * CAP;
    let stopped_at = |workflow: &str, cap: i64, need: u32| {
        let run = r.run(workflow, "manual", &["draft"]);
        let step = r.begin(&run, "draft", "first");
        let caps = CallCaps {
            company_week: Some(cap),
            ..no_caps()
        };
        let (breach, _) = breach_of(r.reserve(&step, need, &week, caps));
        r.pause_at(&run, &step, breach)
    };
    let over = |cap: i64| u32::try_from(cap + 1).unwrap();
    stopped_at("relay", CAP, over(CAP));
    let standing = stopped_at("other", raised, over(raised));

    let ask = budgets(&r.db, Some(raised)).await.company_ask;
    assert_eq!(ask.expect("the ask that stands").id, standing);
}

/// How `agentic status` writes the amounts and tokens of `s`.
fn as_status(s: &SpendDto) -> String {
    assert!(!s.unknown);
    assert_eq!(s.company.len(), 1);
    format!(
        "{} {} · USD {} · ",
        s.company[0].currency,
        units(s.company[0].micro),
        units(s.usd_micro)
    )
}

#[tokio::test]
async fn the_costs_route_gives_the_numbers_agentic_status_prints() {
    let cli = cli();
    let (root, r) = project(&cli);
    let (week, month) = now_periods();
    let run = r.run("relay", "manual", &["draft", "check"]);
    let one = r.begin(&run, "draft", "first");
    r.spend(&one, 1_500_000, &week);
    r.spend(&one, 40_000, EARLY_WEEK);
    let two = r.begin(&run, "check", "second");
    r.spend(&two, 20_000, &week);
    let other = r.run("second", "manual", &["draft"]);
    let open = r.begin(&other, "draft", "first");
    r.reserve(&open, 300_000, &week, no_caps()).unwrap();

    let got = costs(&r.db).await;
    drop(r.store);
    let status = cli.status(&root);
    let has = |head: &str, s: &SpendDto| {
        let want = format!("  {head}  {}", as_status(s));
        assert!(
            status.out.lines().any(|l| l.starts_with(&want)),
            "{want:?} in:\n{}",
            status.out
        );
    };

    assert_eq!(
        (got.currency.as_str(), got.week.as_str(), got.month.as_str()),
        ("EUR", week.as_str(), month.as_str())
    );
    assert_eq!(got.weeks.len(), 2);
    for w in &got.weeks {
        let line = status
            .out
            .lines()
            .find(|l| l.starts_with("  week ") && l.contains(&w.key))
            .unwrap_or_else(|| panic!("week {} in:\n{}", w.key, status.out));
        assert!(line.contains(&as_status(&w.spend)), "{line}");
    }
    // Every seat's and team's own week, and the week's total.
    let seats: Vec<(&str, i64)> = got
        .this_week
        .seats
        .iter()
        .map(|l| (l.key.as_str(), l.spend.usd_micro))
        .collect();
    assert_eq!(seats, [("first", 1_500_000), ("second", 20_000)]);
    assert_eq!(got.this_week.total.usd_micro, 1_520_000);
    assert_eq!(got.this_week.total.calls, 2);
    assert_eq!(got.this_week.teams.len(), 1);
    // `second` spent in this week alone, so its line is status's own.
    has("seat second", &got.this_week.seats[1].spend);
    // The open call is apart, never in the settled sums.
    assert_eq!(got.reserved.usd_micro, 300_000);
    assert_eq!(got.reserved.calls, 1);
    assert!(
        status.out.contains(&format!(
            "reserved, not settled: {}",
            as_status(&got.reserved).trim_end_matches(" · ")
        )),
        "{}",
        status.out
    );
    // The runs, newest first; one with nothing settled is there at zero.
    let runs: Vec<(&str, i64)> = got
        .runs
        .iter()
        .map(|x| (x.id.as_str(), x.spend.usd_micro))
        .collect();
    assert_eq!(runs, [(other.as_str(), 0), (run.as_str(), 1_560_000)]);
    let line = status
        .out
        .lines()
        .find(|l| l.contains(&run) && l.contains("EUR"))
        .expect("the run's line");
    assert!(line.contains(&as_status(&got.runs[1].spend)), "{line}");
}

/// A local call: zero in the company currency, with its tokens and time.
#[tokio::test]
async fn a_local_call_is_zero_with_its_tokens_and_time() {
    let cli = cli();
    let (_root, r) = project(&cli);
    let (week, _) = now_periods();
    let run = r.run("relay", "manual", &["draft"]);
    let step = r.begin(&run, "draft", "first");
    let call = new_id();
    let mut cmd = r.reserve_cmd(&step, &call, 900, &week, eur(), no_caps());
    if let WriteCommand::ReserveCall { price, .. } = &mut cmd {
        price.output_micro_usd_per_mtok = 0;
        price.local = true;
    }
    r.exec(cmd).unwrap();
    r.settle(&call, Some(700));

    let got = costs(&r.db).await;

    let s = &got.this_week.seats[0].spend;
    assert!(s.local);
    assert_eq!((s.usd_micro, s.company[0].micro), (0, 0));
    assert_eq!((s.input_tokens, s.output_tokens), (0, 700));
    assert!(s.millis.is_some());
}

/// Story 12.25: a paid service's calls are in every meter, listed by
/// Source, their excess apart, and never shown with tokens: the same
/// numbers in the budgets, the costs and `agentic status`.
#[tokio::test]
async fn service_spend_is_in_every_meter_and_listed_by_source() {
    use am_store::{LoadCommand, NewServiceCall, ServiceCommand};
    let cli = cli();
    let (root, r) = project(&cli);
    let (week, month) = now_periods();
    let model = r.run("relay", "manual", &["draft"]);
    let step = r.begin(&model, "draft", "first");
    let call = r
        .reserve(&step, 1_500_000, &week, CallCaps::none(month.clone()))
        .unwrap();
    r.settle(&call, None);

    let (run, load) = (new_id(), new_id());
    r.exec(WriteCommand::Load(LoadCommand::Begin {
        run_id: run.clone(),
        step_run_id: load.clone(),
        source_id: "a-source".into(),
        origin: "trigger".into(),
    }))
    .unwrap();
    let reserve = |units: u64| {
        let id = new_id();
        r.exec(WriteCommand::Service(ServiceCommand::Reserve(Box::new(
            NewServiceCall {
                id: id.clone(),
                step_run_id: load.clone(),
                load_seat: Some("second".into()),
                service_id: "crawly".into(),
                unit: "credit".into(),
                units,
                price: am_domain::money::ServicePrice {
                    micro_usd_per_unit: 10_000,
                    local: false,
                },
                rate: eur(),
                team: "core".into(),
                week: week.clone(),
                caps: CallCaps::none(month.clone()),
            },
        ))))
        .unwrap();
        id
    };
    let used = reserve(2);
    r.exec(WriteCommand::Service(ServiceCommand::Sent {
        id: used.clone(),
    }))
    .unwrap();
    r.exec(WriteCommand::Service(ServiceCommand::Settle {
        id: used,
        units: Some(5),
    }))
    .unwrap();
    reserve(4);
    // Never sent: it is in no list.
    let unsent = reserve(9);
    r.exec(WriteCommand::Service(ServiceCommand::Release {
        id: unsent,
    }))
    .unwrap();

    let meter = budgets(&r.db, Some(CAP)).await;
    let c = &meter.company_week;
    assert_eq!((c.settled_micro, c.reserved_micro), (1_550_000, 40_000));
    let got = costs(&r.db).await;
    drop(r.store);
    let status = cli.status(&root).out;
    for period in [&got.this_week, &got.this_month] {
        assert_eq!(period.total.usd_micro, 1_550_000);
        assert_eq!((period.total.calls, period.total.service_calls), (2, 1));
        let second = period.seats.iter().find(|l| l.key == "second").unwrap();
        assert_eq!(second.spend.usd_micro, 50_000);
        assert_eq!(period.teams[0].spend.usd_micro, 1_550_000);
        assert_eq!(period.sources.len(), 1);
        let line = &period.sources[0];
        assert_eq!(
            (
                line.source.as_str(),
                line.service.as_str(),
                line.unit.as_str()
            ),
            ("a-source", "crawly", "credit")
        );
        assert_eq!((line.units, line.spend.usd_micro), (5, 50_000));
        assert_eq!(line.excess_micro_usd, 30_000);
        assert_eq!(line.excess[0].micro, 30_000);
    }
    assert_eq!(got.reserved.usd_micro, 40_000);
    let listed = got.runs.iter().find(|x| x.id == run).unwrap();
    assert_eq!(listed.spend.usd_micro, 50_000);

    let line_of = |head: &str| {
        status
            .lines()
            .find(|l| l.trim_start().starts_with(head))
            .unwrap_or_else(|| panic!("{head} in:\n{status}"))
    };
    let source = line_of("source a-source");
    for words in ["EUR 0.05", "5 credit", "`crawly`", "EUR 0.03 above"] {
        assert!(source.contains(words), "{words}: {source}");
    }
    for head in ["source a-source", "seat second", &run] {
        let line = line_of(head);
        assert!(!line.contains("tokens"), "{line}");
        assert!(line.contains("EUR 0.05"), "{line}");
    }
    assert!(line_of("team core").contains("1 service call"));
    assert!(line_of("reserved, not settled").contains("EUR 0.04"));
}

#[tokio::test]
async fn the_costs_route_only_reads() {
    let cli = cli();
    let (_root, r) = project(&cli);
    let before = r.audit().len();
    assert!(costs(&r.db).await.runs.is_empty());
    assert_eq!(r.audit().len(), before);
}

/// Story 5.38 (DR-495): the `runs` list stops at the newest hundred, says
/// how many there are, and the sums still cover every run.
#[tokio::test]
async fn the_runs_list_has_a_limit_and_the_sums_cover_every_run() {
    let cli = cli();
    let (_root, r) = project(&cli);
    let (week, _) = now_periods();
    let oldest = r.run("relay", "manual", &["draft"]);
    let step = r.begin(&oldest, "draft", "first");
    r.spend(&step, 1_500_000, &week);
    let mut newest = String::new();
    r.finish_step(&step);
    r.finish_run(&oldest);
    for i in 0..104 {
        newest = r.run(&format!("wf-{i}"), "manual", &["draft"]);
    }

    let answer = get(&r.db, None, "/api/v1/costs").await;

    assert_eq!(answer.status, 200, "{}", answer.text());
    let body: serde_json::Value = serde_json::from_str(&answer.body).unwrap();
    let runs = body["runs"].as_array().unwrap();
    assert_eq!(runs.len(), 100, "the newest hundred");
    assert_eq!(body["runsTotal"], 105);
    assert_eq!(runs[0]["id"], newest.as_str());
    assert!(
        runs.iter().all(|x| x["id"] != oldest.as_str()),
        "the oldest run is past the limit"
    );
    assert_eq!(
        body["thisWeek"]["total"]["usdMicro"], 1_500_000,
        "the week's sum covers the run the list does not show"
    );
}
