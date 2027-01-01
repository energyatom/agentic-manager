//! Story 12.25 trust test (AD-9, AD-39, AD-20; RULE-11): a load that reads
//! through a paid service reserves the most a page can cost before it asks
//! for it, against every cap; ends at a cap with a Budget ask and no call;
//! settles from what the service reports, which is untrusted; and leaves no
//! reservation open however it ends. No paid connector ships yet, so the
//! service is a fixture connector. No network, no real model.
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

use std::sync::{Arc, Mutex};
use std::time::Duration;

use am_app::cli::RunContext;
use am_app::runtime::Opened;
use am_app::web_sources::{ProjectSources, paid_service};
use am_config::ModelRef;
use am_domain::money::service_cost;
use am_domain::{
    Actor, BoxFuture, CleanupPolicy, FetchRefused, HumanActor, InboxKind, LlmProvider, LoadLimits,
    PageConnector, PageRead, PageRows, SourceSpec,
};
use am_engine::sources::{LoadStart, StopMark, end_interrupted_loads};
use am_engine::web_load::{
    PageOutcome, PaidService, TableTarget, begin_load, finish_load, test_page,
};
use am_server::{SourceDesk, SourceRefusal};
use am_store::{BudgetLine, CapScope, WriteCommand, raise_once_reach};
use am_testkit::{FakeClock, FakeLlm, FakeProjectIdentity, FakeTerminal, ScriptedTurn};
use rusqlite::Connection;
use web::*;

const PAID: &str = "paid";
/// What the fixture service's prices say one credit costs, in micro-EUR.
const CREDIT: i64 = 10_000;
const CANARY: &str = "canary-from-the-service";

fn owner() -> Actor {
    Actor::from(person())
}

fn person() -> HumanActor {
    HumanActor::new("owner", "Owner")
}

#[derive(Clone, Copy, PartialEq)]
enum At {
    /// Asked for the most a page can use: before its reservation.
    Most,
    /// The request itself.
    Read,
}

/// A crawl service that reads a page for credits.
struct Service {
    pages: usize,
    most: Option<u64>,
    /// What it says a call used, in its own words.
    used: Option<&'static str>,
    asked: Mutex<Vec<String>>,
    /// What happens as the load reaches a point of a page.
    on: Box<dyn Fn(At) + Send + Sync>,
    /// Never answers.
    hangs: bool,
}

impl Service {
    fn of(pages: usize, most: u64, used: Option<&'static str>) -> Service {
        Service {
            pages,
            most: Some(most),
            used,
            asked: Mutex::new(Vec::new()),
            on: Box::new(|_| {}),
            hangs: false,
        }
    }

    fn asked(&self) -> usize {
        self.asked.lock().unwrap().len()
    }
}

impl PageConnector for Service {
    fn kind(&self) -> &'static str {
        "http-reader"
    }
    fn pages(&self) -> Vec<String> {
        (1..=self.pages).map(numbered).collect()
    }
    fn most_units(&self, _url: &str) -> Option<u64> {
        (self.on)(At::Most);
        self.most
    }
    fn read(&self, url: String, _max_bytes: u64) -> BoxFuture<PageRead> {
        self.asked.lock().unwrap().push(url.clone());
        (self.on)(At::Read);
        let (used, hangs) = (self.used.map(String::from), self.hangs);
        Box::pin(async move {
            if hangs {
                std::future::pending::<()>().await;
            }
            PageRead {
                bytes: 1,
                rows: Ok(PageRows {
                    url,
                    sha256: "c".repeat(64),
                    rows: Vec::new(),
                    rejected: Vec::new(),
                }),
                used,
            }
        })
    }
}

/// The project with a paid Source, its price and `seat_week` / `company_week`
/// caps (company-currency units).
fn project(limits: &str, seat_week: Option<&str>, company_week: Option<&str>) -> Web {
    let w = Web::new();
    w.add_source(PAID, 3, limits);
    edit(&w, "sources/paid.yaml", |t| format!("{t}account: crawly\n"));
    if let Some(cap) = seat_week {
        edit(&w, "seats/keeper.md", |t| {
            t.replace(
                "team: core\n",
                &format!("team: core\nbudget:\n  per_week: {cap}\n"),
            )
        });
    }
    if let Some(cap) = company_week {
        edit(&w, "company.yaml", |t| {
            format!("{t}budget:\n  per_week: {cap}\n")
        });
    }
    prices(&w, &service_price("crawly"));
    let accounts = w.env.places.user.accounts_file();
    std::fs::create_dir_all(accounts.parent().unwrap()).unwrap();
    let listed = std::fs::read(am_testkit::fixture("accounts/sources.yaml")).unwrap();
    std::fs::write(accounts, listed).unwrap();
    w.env.owner_confirms_files();
    w
}

fn edit(w: &Web, file: &str, change: impl Fn(&str) -> String) {
    let path = w.env.root.join(file);
    let text = std::fs::read_to_string(&path).unwrap();
    let changed = change(&text);
    assert_ne!(changed, text, "{file}");
    std::fs::write(path, changed).unwrap();
}

fn service_price(id: &str) -> String {
    format!("services:\n  - id: {id}\n    unit: credit\n    usd_per_unit: 0.01\n")
}

fn prices(w: &Web, services: &str) {
    let dir = w.env.root.join("models");
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(
        dir.join("prices.yaml"),
        format!(
            "schema_version: 2\nupdated: 2026-12-01\nrates:\n  - currency: EUR\n    per_usd: 1.0\n{services}"
        ),
    )
    .unwrap();
}

fn spec() -> SourceSpec {
    SourceSpec {
        id: PAID.into(),
        connector: "http-reader".into(),
        owner_seat: "keeper".into(),
        cleanup: CleanupPolicy::Keep,
        table_output: true,
        limits: LoadLimits::default(),
    }
}

fn target() -> TableTarget {
    TableTarget {
        table_id: "pages".into(),
        key: "address".into(),
        columns: vec!["address".into(), "title".into()],
    }
}

/// The Source's price and caps, as the app works them out.
fn terms(w: &Web) -> Result<Option<PaidService>, String> {
    let snapshot = am_config::load(&w.env.root).unwrap().snapshot.unwrap();
    paid_service(&w.env.places, &snapshot, &snapshot.sources()[PAID])
}

async fn load(w: &Web, opened: &Opened, service: &Arc<Service>) -> Result<PageOutcome, String> {
    let paid = terms(w).unwrap();
    load_with(opened, service, paid.as_ref()).await
}

async fn load_with(
    opened: &Opened,
    service: &Arc<Service>,
    paid: Option<&PaidService>,
) -> Result<PageOutcome, String> {
    let store = &opened.store;
    let begun = begin_load(store, owner(), &spec(), StopMark::now(store).unwrap()).unwrap();
    finish_load(store, begun, &spec(), service.clone(), &target(), paid).await
}

/// One `service_spend` row.
#[derive(Debug, Clone, PartialEq)]
struct Row {
    sent: String,
    ended_as: Option<String>,
    reserved: i64,
    settled: Option<i64>,
    excess: i64,
}

fn rows(w: &Web) -> Vec<Row> {
    let c = Connection::open(w.env.layout.state_db()).unwrap();
    let mut st = c
        .prepare(
            "SELECT sent, ended_as, reserved_micro_company, settled_micro_company, excess_micro_company
             FROM service_spend ORDER BY rowid",
        )
        .unwrap();
    st.query_map([], |r| {
        Ok(Row {
            sent: r.get(0)?,
            ended_as: r.get(1)?,
            reserved: r.get(2)?,
            settled: r.get(3)?,
            excess: r.get(4)?,
        })
    })
    .unwrap()
    .collect::<Result<_, _>>()
    .unwrap()
}

fn ended(ended_as: &str, sent: &str, reserved: i64, settled: i64, excess: i64) -> Row {
    Row {
        sent: sent.into(),
        ended_as: Some(ended_as.into()),
        reserved,
        settled: Some(settled),
        excess,
    }
}

/// An active schedule of `workflow`.
fn schedule(opened: &Opened, workflow: &str) -> String {
    let id = am_store::new_id();
    let next = "2027-01-05T08:00:00Z".to_string();
    let w = opened.store.writer();
    let app = Actor::System {
        component: "scheduler".into(),
    };
    w.exec(
        app,
        WriteCommand::SyncTrigger {
            trigger_id: id.clone(),
            workflow: workflow.into(),
            index: 0,
            cron: "0 8 * * 2".into(),
            tz: "UTC".into(),
            catch_up: "once".into(),
            next_fire: Some(next.clone()),
        },
    )
    .unwrap();
    w.exec(
        owner(),
        WriteCommand::ResumeTrigger {
            trigger_id: id.clone(),
            next_fire: next,
        },
    )
    .unwrap();
    id
}

fn state(w: &Web, trigger: &str) -> String {
    w.env.reader().trigger(trigger).unwrap().unwrap().state
}

/// The ticket's first case: nothing is called, the load ends in the same
/// transaction as its Budget ask, and a second load uses the open ask.
#[tokio::test]
async fn a_reservation_past_the_seats_week_calls_nothing_and_asks() {
    let w = project("", Some("0.025"), None);
    let opened = w.env.open();
    let (own, other) = (
        schedule(&opened, "source:paid"),
        schedule(&opened, "source:listing"),
    );
    let service = Arc::new(Service::of(3, 1, Some("1")));

    let outcome = load(&w, &opened, &service).await.unwrap();
    assert_eq!(service.asked(), 2, "the third page is never asked for");
    assert_eq!((outcome.status.as_str(), outcome.left), ("failed", 1));
    assert_eq!(w.report(&outcome.run_id).len(), 2, "stored pages stay");
    let reader = w.env.reader();
    let items = reader.inbox_items(&outcome.run_id).unwrap();
    assert_eq!(items.len(), 1, "{items:?}");
    let ask = &items[0];
    assert_eq!(ask.kind, InboxKind::BudgetAsk);
    assert_eq!(outcome.ask.as_ref(), Some(&ask.id));
    let body = ask.body.words();
    for words in [
        "Source `paid`",
        "seat week cap of `keeper`",
        "EUR 0.025",
        "EUR 0.02 is already settled or reserved",
        "EUR 0.01 more",
        "Nothing was called.",
        "Once spend is over the cap, only a use that costs nothing and runs on this Mac goes on.",
        SEAT_PAUSED,
    ] {
        assert!(body.contains(words), "{words}: {body}");
    }
    assert!(!body.contains(STAYS_ACTIVE), "{body}");
    let breach = &reader.budget_breaches(&outcome.run_id).unwrap()[0];
    assert_eq!(breach.scope, "seat_week");
    assert_eq!(
        (
            breach.spend_micro,
            breach.reservation_micro,
            breach.cap_micro
        ),
        (2 * CREDIT, CREDIT, 25_000)
    );
    // The seat's paid Source stops; a Source that costs nothing goes on.
    assert_eq!(state(&w, &own), "paused:budget");
    assert_eq!(state(&w, &other), "active");
    assert_eq!(rows(&w).len(), 2, "a refused reservation leaves no row");

    let again = load(&w, &opened, &service).await.unwrap();
    assert_eq!(service.asked(), 2);
    assert_eq!(again.status, "failed");
    assert!(reader.inbox_items(&again.run_id).unwrap().is_empty());
    assert_eq!(
        reader.budget_breaches(&again.run_id).unwrap()[0].item_id,
        ask.id
    );
    assert_eq!(again.ask.as_ref(), Some(&ask.id));
}

/// Story 12.28: [`project`] with more Sources of the same seat, each reading
/// through an Account of its own: `here` on this Mac, `gratis` priced at 0,
/// `unpriced` with no price, `search` through an Account that is no crawl
/// service, and `gone` through one this Mac does not have.
fn with_free_sources(seat_week: Option<&str>, company_week: Option<&str>) -> Web {
    let w = project("", seat_week, company_week);
    for id in ["here", "gratis", "unpriced", "search", "gone"] {
        w.add_source(id, 1, "");
        edit(&w, &format!("sources/{id}.yaml"), |t| {
            format!("{t}account: {id}\n")
        });
    }
    std::fs::write(
        w.env.places.user.accounts_file(),
        "schema_version: 2\naccounts:\n  - id: crawly\n    provider: firecrawl\n    base_url: https://crawl.example.org\n  - id: here\n    provider: firecrawl\n    base_url: http://localhost:3002\n  - id: gratis\n    provider: firecrawl\n    base_url: https://gratis.example.org\n  - id: unpriced\n    provider: firecrawl\n    base_url: https://unpriced.example.org\n  - id: search\n    provider: searxng-remote\n    base_url: http://127.0.0.1:8888\n",
    )
    .unwrap();
    prices(
        &w,
        &format!(
            "{}  - id: gratis\n    unit: credit\n    usd_per_unit: 0\n",
            service_price("crawly")
        ),
    );
    w.env.owner_confirms_files();
    w
}

/// An active schedule of each of the seat's Sources and of its workflow.
fn schedules_of_the_seat(opened: &Opened) -> Vec<(&'static str, String)> {
    [
        "review",
        "source:paid",
        "source:unpriced",
        "source:search",
        "source:gone",
        "source:here",
        "source:gratis",
        "source:listing",
    ]
    .map(|of| (of, schedule(opened, of)))
    .to_vec()
}

/// The seat's workflow, its paid Source and those whose price cannot be
/// decided are paused; those that cost nothing are not.
fn assert_only_the_paid_are_paused(w: &Web, schedules: &[(&'static str, String)]) {
    let free = ["source:here", "source:gratis", "source:listing"];
    assert_active(w, schedules, &free);
}

/// `active` are active, and the other schedules paused.
fn assert_active(w: &Web, schedules: &[(&'static str, String)], active: &[&str]) {
    for (of, id) in schedules {
        let expected = if active.contains(of) {
            "active"
        } else {
            "paused:budget"
        };
        assert_eq!(state(w, id), expected, "{of}");
    }
}

/// Decision 10 (owner, 2026-12-30, DR-554): a seat's cap pauses the seat's
/// workflows and its paid Sources, and nothing that costs nothing.
#[tokio::test]
async fn a_seats_cap_pauses_only_its_paid_sources() {
    let w = with_free_sources(Some("0.015"), None);
    let opened = w.env.open();
    let schedules = schedules_of_the_seat(&opened);
    let service = Arc::new(Service::of(2, 1, Some("1")));
    let outcome = load(&w, &opened, &service).await.unwrap();
    assert_eq!((outcome.status.as_str(), service.asked()), ("failed", 1));
    let reader = w.env.reader();
    assert_eq!(
        reader.budget_breaches(&outcome.run_id).unwrap()[0].scope,
        "seat_week",
        "a paid Source counts in its seat's cap"
    );
    assert_only_the_paid_are_paused(&w, &schedules);
    let paused = reader
        .inbox_items(&outcome.run_id)
        .unwrap()
        .remove(0)
        .body
        .words()
        .to_string();
    assert!(paused.contains(SEAT_PAUSED), "{paused}");
    assert!(!paused.contains("free ones too"), "{paused}");
}

/// What the Budget ask of a seat's cap says is paused.
const SEAT_PAUSED: &str = "The active schedules of the seat's workflows, and of its Sources that cost money or whose price cannot be decided, are paused (budget)";

/// What the ask of a refused load says when the schedule of its Source is not
/// paused.
const STAYS_ACTIVE: &str = "This Source's schedule stays active: its next loads are refused again, under this same ask, until the cap or its period changes.";

/// The terms of the Source `id`, as the app works them out.
fn terms_of(w: &Web, id: &str) -> Result<Option<PaidService>, String> {
    let snapshot = am_config::load(&w.env.root).unwrap().snapshot.unwrap();
    paid_service(&w.env.places, &snapshot, &snapshot.sources()[id])
}

/// A load of the Source `id`, of one page, started as `start` says.
async fn load_of(
    w: &Web,
    opened: &Opened,
    id: &str,
    start: impl Into<LoadStart>,
    service: &Arc<Service>,
) -> PageOutcome {
    let paid = terms_of(w, id).unwrap();
    let spec = SourceSpec {
        id: id.into(),
        ..spec()
    };
    let store = &opened.store;
    let begun = begin_load(store, start, &spec, StopMark::now(store).unwrap()).unwrap();
    finish_load(
        store,
        begun,
        &spec,
        service.clone(),
        &target(),
        paid.as_ref(),
    )
    .await
    .unwrap()
}

/// The fire of `day` of January 2027, by the schedules of [`schedule`].
fn fire(day: u32) -> LoadStart {
    LoadStart::Schedule(am_domain::Fire {
        scheduled_for: format!("2027-01-{day:02}T08:00:00.000Z"),
        day_from: format!("2027-01-{:02}T08:00:00.000Z", day - 1),
        next_fire: format!("2027-01-{:02}T08:00:00.000Z", day + 7),
        ..Default::default()
    })
}

/// Story 12.38 (DR-559, option B): over the seat's cap or the company's, a
/// load through a service on this Mac goes on, and is in the books at 0.
#[tokio::test]
async fn over_a_cap_a_load_through_a_service_on_this_mac_goes_on() {
    for (seat, company) in [(Some("0.04"), None), (None, Some("0.04"))] {
        let w = with_free_sources(seat, company);
        let opened = w.env.open();
        let over = Arc::new(Service::of(1, 2, Some("5")));
        load(&w, &opened, &over).await.unwrap();
        schedule(&opened, "source:here");
        let service = Arc::new(Service::of(1, 1, Some("1")));
        for (start, asked) in [(LoadStart::By(owner()), 1), (fire(5), 2)] {
            let ran = load_of(&w, &opened, "here", start, &service).await;
            assert_eq!((ran.status.as_str(), service.asked()), ("succeeded", asked));
            assert!(ran.ask.is_none());
            assert_eq!(rows(&w).pop(), Some(ended("usage", "yes", 0, 0, 0)));
        }
        let paid = load(&w, &opened, &service).await.unwrap();
        assert_eq!((paid.status.as_str(), service.asked()), ("failed", 2));
    }
}

/// A service elsewhere that is priced at 0 stays refused. Its schedule stays
/// active, the ask says so, and its fires share that ask.
#[tokio::test]
async fn a_cloud_service_priced_at_0_is_refused_and_its_fires_share_one_ask() {
    let (w, schedules) = over_the_seats_cap().await;
    let opened = w.env.open();
    let service = Arc::new(Service::of(1, 1, Some("1")));
    let mut asked = Vec::new();
    for day in [5, 12, 19] {
        let ran = load_of(&w, &opened, "gratis", fire(day), &service).await;
        assert_eq!((ran.status.as_str(), service.asked()), ("failed", 0));
        let ask = ran.ask.unwrap();
        if asked.is_empty() {
            let body = w.env.reader().inbox_items(&ran.run_id).unwrap()[0]
                .body
                .words()
                .to_string();
            assert!(body.contains(STAYS_ACTIVE), "{body}");
            opened.store.writer().leave_stopped(person(), &ask).unwrap();
        } else {
            assert!(w.env.reader().inbox_items(&ran.run_id).unwrap().is_empty());
        }
        asked.push(ask);
    }
    assert!(asked.iter().all(|a| *a == asked[0]), "{asked:?}");
    assert_only_the_paid_are_paused(&w, &schedules);
    // A price or an Account that cannot be found starts no load at all.
    for id in ["unpriced", "gone"] {
        assert!(terms_of(&w, id).is_err(), "{id}");
    }
    // A paused schedule fires nothing, free or not.
    let pause = WriteCommand::PauseTrigger {
        trigger_id: schedules
            .iter()
            .find(|(of, _)| *of == "source:here")
            .unwrap()
            .1
            .clone(),
        reason: "invalid-config".into(),
    };
    let app = Actor::System {
        component: "scheduler".into(),
    };
    opened.store.writer().exec(app, pause).unwrap();
    let here = SourceSpec {
        id: "here".into(),
        ..spec()
    };
    let mark = StopMark::now(&opened.store).unwrap();
    assert!(begin_load(&opened.store, fire(5), &here, mark).is_err());
}

/// The same cap met by a step of the seat's workflow, in a run the app
/// planned: the same schedules pause, and the ask says so.
#[tokio::test]
async fn a_seats_cap_met_by_a_step_pauses_only_its_paid_sources() {
    let (w, schedules) = over_the_seats_cap().await;
    let body = review_is_refused(&w).await;
    assert!(body.contains(SEAT_PAUSED), "{body}");
    assert_only_the_paid_are_paused(&w, &schedules);
}

/// A doubt never lets a Source run on: with an error in the Accounts file no
/// service is known to be free; with no rate for the company currency only
/// one on this Mac is.
#[tokio::test]
async fn a_source_whose_price_cannot_be_decided_is_paused() {
    let (w, schedules) = over_the_seats_cap().await;
    let accounts = w.env.places.user.accounts_file();
    let twice = "  - id: here\n    provider: firecrawl\n    base_url: http://localhost:3002\n";
    let text = std::fs::read_to_string(&accounts).unwrap() + twice;
    std::fs::write(&accounts, text).unwrap();
    review_is_refused(&w).await;
    assert_active(&w, &schedules, &["source:listing"]);

    let (w, schedules) = over_the_seats_cap().await;
    edit(&w, "models/prices.yaml", |t| {
        t.replace("rates:\n  - currency: EUR\n    per_usd: 1.0\n", "")
    });
    w.env.owner_confirms_files();
    review_is_refused(&w).await;
    assert_active(&w, &schedules, &["source:here", "source:listing"]);
}

/// [`with_free_sources`] with the seat's spend over its cap and no page left
/// to be refused, and the seat's schedules, all active. The seat's model is
/// one that a local server forwards, so its step is refused (story 12.38).
async fn over_the_seats_cap() -> (Web, Vec<(&'static str, String)>) {
    let w = with_free_sources(Some("0.04"), None);
    edit(&w, "seats/keeper.md", |t| {
        t.replace("model: example-local\n", "model: example-local-cloud\n")
    });
    w.env.owner_confirms_files();
    let opened = w.env.open();
    let over = Arc::new(Service::of(1, 2, Some("5")));
    let paid = load(&w, &opened, &over).await.unwrap();
    assert_eq!(paid.status, "succeeded");
    let schedules = schedules_of_the_seat(&opened);
    (w, schedules)
}

/// Runs the seat's workflow through the app; its step is refused at the cap.
/// The words of its Budget ask.
async fn review_is_refused(w: &Web) -> String {
    let llm = Arc::new(FakeLlm::new(vec![ScriptedTurn::text("Nothing.")]));
    let served = llm.clone();
    let providers: am_app::cli::Providers =
        Arc::new(move |_: &ModelRef| Ok(served.clone() as Arc<dyn LlmProvider>));
    let ctx = RunContext {
        places: w.env.places.clone(),
        identity: Arc::new(FakeProjectIdentity::new(drop_rig::HOST)),
        terminal: Box::new(FakeTerminal::new()),
        providers: am_app::cli::fixed(providers),
        // The loads reserve in the budget week of the real clock.
        clock: FakeClock::at(&jiff::Timestamp::now().to_string()),
        limits: am_engine::limits::ExecLimits::new(),
        raw_stream: None,
    };
    let argv = vec![
        "review".to_string(),
        "--project".to_string(),
        w.env.root.to_string_lossy().into_owned(),
    ];
    let (mut out, mut err) = (Vec::new(), Vec::new());
    am_app::cli::run(&argv, ctx, &mut out, &mut err).await;
    assert_eq!(llm.calls(), 0, "{}", String::from_utf8_lossy(&err));

    let c = Connection::open(w.env.layout.state_db()).unwrap();
    let run: String = c
        .query_row("SELECT id FROM runs WHERE workflow = 'review'", [], |r| {
            r.get(0)
        })
        .unwrap();
    let items = w.env.reader().inbox_items(&run).unwrap();
    assert_eq!(items.len(), 1, "{items:?}");
    assert_eq!(items[0].kind, InboxKind::BudgetAsk);
    items[0].body.words().to_string()
}

#[tokio::test]
async fn the_companys_cap_pauses_every_schedule() {
    let w = with_free_sources(None, Some("0.005"));
    let opened = w.env.open();
    let schedules = [
        schedule(&opened, "source:listing"),
        schedule(&opened, "review"),
        schedule(&opened, "source:paid"),
        schedule(&opened, "source:unpriced"),
        schedule(&opened, "source:here"),
    ];
    let service = Arc::new(Service::of(1, 1, None));
    let outcome = load(&w, &opened, &service).await.unwrap();
    assert_eq!((outcome.status.as_str(), service.asked()), ("failed", 0));
    for s in &schedules {
        assert_eq!(state(&w, s), "paused:budget");
    }
}

/// Decision 6: the excess is counted, said once, and stops the next call.
#[tokio::test]
async fn usage_above_the_reservation_is_counted_and_the_next_is_refused() {
    let w = project("", Some("0.05"), None);
    let opened = w.env.open();
    let service = Arc::new(Service::of(3, 2, Some("5")));
    let outcome = load(&w, &opened, &service).await.unwrap();
    assert_eq!(service.asked(), 1);
    assert_eq!(
        rows(&w),
        [ended("usage", "yes", 2 * CREDIT, 2 * CREDIT, 3 * CREDIT)]
    );
    let reader = w.env.reader();
    let breach = &reader.budget_breaches(&outcome.run_id).unwrap()[0];
    assert_eq!(breach.spend_micro, 5 * CREDIT, "the excess counts");
    let said: Vec<_> = reader
        .open_notices()
        .unwrap()
        .into_iter()
        .filter(|n| n.title.contains("`paid`"))
        .collect();
    assert_eq!(said.len(), 1, "{said:?}");
    assert!(said[0].body.contains("EUR 0.03"), "{}", said[0].body);
}

/// Decision 5: a report that is missing or no number of units.
#[tokio::test]
async fn missing_usage_settles_at_the_reservation() {
    for used in [None, Some(CANARY), Some("-3"), Some("99999999999999999999")] {
        let w = project("", None, None);
        let opened = w.env.open();
        let service = Arc::new(Service::of(1, 2, used));
        let outcome = load(&w, &opened, &service).await.unwrap();
        assert_eq!(outcome.status, "succeeded");
        assert_eq!(
            rows(&w),
            [ended("reservation", "yes", 2 * CREDIT, 2 * CREDIT, 0)],
            "{used:?}"
        );
    }
}

/// The meters, the caps and the spend `agentic status` and the Costs view
/// read are one set of numbers.
#[tokio::test]
async fn the_meter_counts_settled_and_reserved_service_spend() {
    let w = project("  max_spend_per_load: 1\n", Some("2"), Some("3"));
    let opened = w.env.open();
    load(&w, &opened, &Arc::new(Service::of(1, 2, Some("3"))))
        .await
        .unwrap();
    // A second load whose call is under way.
    let paid = terms(&w).unwrap().unwrap();
    let hangs = Arc::new(Service {
        hangs: true,
        ..Service::of(1, 4, None)
    });
    let running = load_with(&opened, &hangs, Some(&paid));
    assert!(
        tokio::time::timeout(Duration::from_millis(400), running)
            .await
            .is_err()
    );

    let reader = w.env.reader();
    let spend = reader.spend().unwrap();
    assert_eq!(spend.len(), 2);
    let (week, month) = (
        spend[0].week.clone().unwrap(),
        spend[0].month.clone().unwrap(),
    );
    let lines = reader
        .budget_lines(&paid.money.budgets, "EUR", &week, &month)
        .unwrap();
    let line = |scope: CapScope| -> &BudgetLine {
        lines
            .iter()
            .find(|l| l.scope == scope)
            .unwrap_or_else(|| panic!("{scope:?} in {lines:?}"))
    };
    for scope in [CapScope::SeatWeek, CapScope::CompanyWeek] {
        let l = line(scope);
        assert_eq!(
            (l.settled_micro, l.reserved_micro, l.unchecked),
            (3 * CREDIT, 4 * CREDIT, 0),
            "{scope:?}"
        );
    }
    // The running load's own cap.
    let run = line(CapScope::Run);
    assert_eq!(run.key, spend[1].run_id);
    assert_eq!(
        (run.settled_micro, run.reserved_micro, run.cap_micro),
        (0, 4 * CREDIT, 1_000_000)
    );
    let company = reader.company_week("EUR", &week).unwrap();
    assert_eq!(
        (company.settled_micro_usd, company.reserved_micro_usd),
        (3 * CREDIT, 4 * CREDIT)
    );
    let settled = am_store::SpendSum::settled(&spend);
    assert_eq!(settled.company["EUR"], i128::from(3 * CREDIT));
    assert_eq!((settled.input, settled.output), (0, 0));
    let open = am_store::SpendSum::reserved(&spend);
    assert_eq!(open.company["EUR"], i128::from(4 * CREDIT));
    let of = spend[0].service.as_ref().unwrap();
    assert_eq!(of.source_id.as_deref(), Some(PAID));
    assert_eq!(
        (of.service_id.as_str(), of.unit.as_str()),
        ("crawly", "credit")
    );
    assert_eq!((of.units, of.excess_micro_company), (3, CREDIT));
    assert_eq!(spend[0].seat.as_deref(), Some("keeper"));
    assert_eq!(spend[0].team.as_deref(), Some("core"));
    drop(opened);
}

/// `max_spend_per_load` ends the load, pauses that Source alone, and is
/// lifted only in the Source's file.
#[tokio::test]
async fn max_spend_per_load_stops_the_call() {
    let w = project("  max_spend_per_load: 0.02\n", Some("5"), None);
    let opened = w.env.open();
    let own = schedule(&opened, "source:paid");
    let other = schedule(&opened, "source:listing");
    let service = Arc::new(Service::of(3, 1, None));
    let outcome = load(&w, &opened, &service).await.unwrap();
    assert_eq!((outcome.status.as_str(), service.asked()), ("failed", 2));
    assert_eq!(state(&w, &own), "paused:budget");
    assert_eq!(state(&w, &other), "active");

    let ask = outcome.ask.unwrap();
    let to = 40_000;
    let raised = opened
        .store
        .writer()
        .raise_once(person(), &ask, to, Some(to));
    let breach = &w.env.reader().budget_breaches(&outcome.run_id).unwrap()[0];
    for words in [raised.unwrap_err().to_string(), raise_once_reach(breach)] {
        assert!(words.contains("max_spend_per_load"), "{words}");
        assert!(words.contains("sources/paid.yaml"), "{words}");
    }
    assert!(w.env.reader().budget_raises().unwrap().is_empty());

    // The cap is one load's: the next one has it whole.
    let next = load(&w, &opened, &service).await.unwrap();
    assert_eq!((next.status.as_str(), service.asked()), ("failed", 4));
}

/// Decision 3: a service without a price is refused before any request, in
/// the app's own way in; so is one the company currency has no rate for.
#[tokio::test]
async fn an_unpriced_service_is_refused_before_any_request() {
    let w = project("", None, None);
    for (services, named) in [
        (service_price("other"), "crawly"),
        (String::new(), "crawly"),
    ] {
        prices(&w, &services);
        w.env.owner_confirms_files();
        let ran = w.load(PAID).await;
        assert_eq!(ran.code, 1);
        for words in [named, "models/prices.yaml", "services"] {
            assert!(ran.err.contains(words), "{words}: {}", ran.err);
        }
        assert!(terms(&w).is_err());
    }
    std::fs::write(
        w.env.root.join("models/prices.yaml"),
        format!(
            "schema_version: 2\nupdated: 2026-12-01\n{}",
            service_price("crawly")
        ),
    )
    .unwrap();
    w.env.owner_confirms_files();
    let ran = w.load(PAID).await;
    assert_eq!(ran.code, 1);
    assert!(ran.err.contains("rates"), "{}", ran.err);

    // A connector that says it costs, with no price for it.
    let opened = w.env.open();
    let service = Arc::new(Service::of(2, 1, None));
    assert!(load_with(&opened, &service, None).await.is_err());
    assert_eq!(service.asked(), 0);
    assert!(rows(&w).is_empty());
    assert!(w.requested().is_empty());
    let runs = w.env.reader().load_runs(PAID).unwrap();
    assert_eq!(runs.len(), 1, "a refused load starts no run");
    assert_eq!(runs[0].status, "failed");
}

/// A connector that does not say what a page of a paid service can cost
/// reserves nothing, so it asks for nothing.
#[tokio::test]
async fn a_paid_source_whose_connector_names_no_cost_asks_for_nothing() {
    let w = project("", None, None);
    let opened = w.env.open();
    let silent = Arc::new(Service {
        most: None,
        ..Service::of(2, 0, Some("5"))
    });
    assert!(load(&w, &opened, &silent).await.is_err());
    assert_eq!(silent.asked(), 0);
    assert_eq!(w.env.reader().load_runs(PAID).unwrap()[0].status, "failed");
}

/// Decisions 3 and 16.
#[tokio::test]
async fn a_service_on_this_mac_costs_nothing_and_a_free_page_has_no_row() {
    let w = project("", Some("0"), None);
    std::fs::write(
        w.env.places.user.accounts_file(),
        "schema_version: 2\naccounts:\n  - id: crawly\n    provider: firecrawl\n    base_url: http://localhost:3002\n",
    )
    .unwrap();
    prices(&w, "");
    w.env.owner_confirms_files();
    let opened = w.env.open();
    let service = Arc::new(Service::of(1, 2, Some("7")));
    let outcome = load(&w, &opened, &service).await.unwrap();
    assert_eq!(outcome.status, "succeeded");
    assert_eq!(rows(&w), [ended("usage", "yes", 0, 0, 0)]);
    assert_eq!(
        w.env.reader().spend().unwrap()[0]
            .service
            .as_ref()
            .unwrap()
            .units,
        7
    );
    assert!(w.env.reader().open_notices().unwrap().is_empty());

    let free = Arc::new(Service {
        most: None,
        ..Service::of(2, 0, None)
    });
    assert_eq!(load(&w, &opened, &free).await.unwrap().status, "succeeded");
    assert_eq!((free.asked(), rows(&w).len()), (2, 1));
}

/// A service whose point `when` presses Stop everything.
fn stopped_at(opened: &Opened, when: At) -> Arc<Service> {
    let writer = opened.store.writer();
    Arc::new(Service {
        on: Box::new(move |at| {
            if at == when {
                writer
                    .exec(owner(), WriteCommand::SetGlobalStop { nonce: None })
                    .unwrap();
            }
        }),
        hangs: true,
        ..Service::of(2, 2, Some("1"))
    })
}

/// Decision 11: Stop before the request releases the money; after it, the
/// call counts at its reservation.
#[tokio::test]
async fn a_stop_before_sending_releases_and_after_sending_settles() {
    for (when, asked, left) in [
        (At::Most, 0, ended("released", "no", 2 * CREDIT, 0, 0)),
        (
            At::Read,
            1,
            ended("reservation", "yes", 2 * CREDIT, 2 * CREDIT, 0),
        ),
    ] {
        let w = project("", None, None);
        let opened = w.env.open();
        let service = stopped_at(&opened, when);
        assert!(load(&w, &opened, &service).await.is_err());
        assert_eq!(service.asked(), asked);
        assert_eq!(rows(&w), [left]);
        let runs = w.env.reader().load_runs(PAID).unwrap();
        assert_eq!(runs[0].status, "failed");
    }
}

/// Story 12.31: a stop pressed while a free page is read means no request for
/// the next one, however soon this one is answered.
#[tokio::test]
async fn a_stop_during_a_free_page_asks_for_no_other() {
    let w = project("", None, None);
    let opened = w.env.open();
    let writer = opened.store.writer();
    let free = Arc::new(Service {
        most: None,
        on: Box::new(move |at| {
            if at == At::Read {
                let stop = WriteCommand::SetGlobalStop { nonce: None };
                writer.exec(owner(), stop).unwrap();
            }
        }),
        ..Service::of(3, 0, None)
    });
    let ended = load_with(&opened, &free, None).await;
    assert_eq!(free.asked(), 1, "{ended:?}");
    assert!(ended.unwrap_err().contains("Stop everything was pressed"));
}

/// However a load ends: broken off by an error of the connector's, or left
/// by a process that is gone.
#[tokio::test]
async fn no_ended_load_keeps_an_open_reservation() {
    let at_reservation = ended("reservation", "yes", 2 * CREDIT, 2 * CREDIT, 0);
    let w = project("", None, None);
    let opened = w.env.open();
    let store = opened.store.handle();
    let paid = terms(&w).unwrap();
    let breaks = Arc::new(Service {
        on: Box::new(|at| assert!(at != At::Read, "the connector breaks")),
        ..Service::of(1, 2, None)
    });
    let broken = tokio::spawn(async move {
        let begun = begin_load(&store, owner(), &spec(), StopMark::now(&store).unwrap()).unwrap();
        finish_load(&store, begun, &spec(), breaks, &target(), paid.as_ref()).await
    });
    assert!(broken.await.is_err());
    assert_eq!(rows(&w), std::slice::from_ref(&at_reservation));

    // The process ends while the call is under way.
    let hangs = Arc::new(Service {
        hangs: true,
        ..Service::of(1, 2, None)
    });
    let left = load(&w, &opened, &hangs);
    assert!(
        tokio::time::timeout(Duration::from_millis(400), left)
            .await
            .is_err()
    );
    assert_eq!(rows(&w)[1].ended_as, None, "open while it runs");
    end_interrupted_loads(&opened.store).unwrap();
    assert_eq!(rows(&w)[1], at_reservation);
}

/// Decision 9.
#[tokio::test]
async fn raise_once_on_an_ended_load_starts_nothing() {
    let w = project("", Some("0.02"), None);
    let opened = w.env.open();
    let own = schedule(&opened, "source:paid");
    let service = Arc::new(Service::of(3, 1, None));
    let stopped = load(&w, &opened, &service).await.unwrap();
    let ask = stopped.ask.unwrap();
    let writer = opened.store.writer();
    let raise = |to: i64, again: Option<i64>| writer.raise_once(person(), &ask, to, again);
    assert!(
        raise(29_999, Some(29_999)).is_err(),
        "less than the call needs"
    );
    assert!(raise(30_000, None).is_err(), "typed once");
    assert!(raise(30_000, Some(40_000)).is_err());
    let breach = &w.env.reader().budget_breaches(&stopped.run_id).unwrap()[0];
    let reach = raise_once_reach(breach);
    assert!(reach.contains("starts nothing"), "{reach}");

    raise(30_000, Some(30_000)).unwrap();
    let reader = w.env.reader();
    assert_eq!(reader.budget_raises().unwrap().len(), 1);
    assert_eq!(state(&w, &own), "paused:budget", "a person resumes it");
    let runs = reader.load_runs(PAID).unwrap();
    assert_eq!((runs.len(), runs[0].status.as_str()), (1, "failed"));
    assert_eq!(service.asked(), 2);
    assert!(raise(40_000, Some(40_000)).is_err(), "answered once");

    // The person loads again: one page fits, then a new ask at the new cap.
    let next = load(&w, &opened, &service).await.unwrap();
    assert_eq!((next.status.as_str(), service.asked()), ("failed", 3));
    assert_ne!(next.ask.unwrap(), ask);
}

/// A test shows its cost before it runs (AD-39); until it can, a test of a
/// paid Source is refused in plain words.
#[tokio::test]
async fn a_test_of_a_paid_source_is_refused() {
    let w = project("", None, None);
    let ran = w.sources(&["test", PAID]).await;
    assert_eq!(ran.code, 1);
    let opened = w.env.open();
    let mut desk = ProjectSources::new(
        w.env.places.clone(),
        w.env.root.clone(),
        Arc::new(opened.store.handle()),
        egress_over(&w.transport),
    );
    desk.parser = Some(Ok(drop_rig::isolated(&w.env.helper)));
    let from_the_app = match desk.test(PAID.into()).await.unwrap_err() {
        SourceRefusal::Terminal(why) | SourceRefusal::Refused(why) => why,
    };
    let service = Arc::new(Service::of(1, 1, None));
    let connector: Arc<dyn PageConnector> = service.clone();
    let mark = StopMark::now(&opened.store).unwrap();
    let from_the_engine = test_page(&opened.store, &spec(), &connector, mark)
        .await
        .unwrap_err();
    for words in [&ran.err, &from_the_app, &from_the_engine] {
        assert!(words.contains("costs money"), "{words}");
        assert!(words.contains("cannot be tested"), "{words}");
    }
    assert_eq!(service.asked(), 0);
    assert!(w.requested().is_empty());
    assert!(rows(&w).is_empty());
}

/// Decision 13: nothing the service said reaches the audit log.
#[tokio::test]
async fn the_audit_holds_ids_and_amounts_only() {
    let w = project("", None, None);
    let opened = w.env.open();
    load(&w, &opened, &Arc::new(Service::of(1, 2, Some(CANARY))))
        .await
        .unwrap();
    load(&w, &opened, &Arc::new(Service::of(1, 1, Some("1"))))
        .await
        .unwrap();
    let stops = stopped_at(&opened, At::Most);
    load(&w, &opened, &stops).await.unwrap_err();

    let mut out = Vec::new();
    let reader = w.env.reader();
    reader.export_audit_jsonl(&mut out).unwrap();
    let log = String::from_utf8(out).unwrap();
    assert!(!log.contains(CANARY));
    let entries: Vec<serde_json::Value> = log
        .lines()
        .map(|l| serde_json::from_str(l).unwrap())
        .collect();
    let of = |action: &str| -> Vec<Vec<String>> {
        entries
            .iter()
            .filter(|e| e["action"] == action)
            .map(|e| {
                // A JSON object's text in the export, or the object itself.
                let args = match &e["args"] {
                    serde_json::Value::String(text) => serde_json::from_str(text).unwrap(),
                    other => other.clone(),
                };
                let mut keys: Vec<String> = args.as_object().unwrap().keys().cloned().collect();
                keys.sort();
                keys
            })
            .collect()
    };
    assert_eq!(
        of("service_call.reserved"),
        vec![
            vec![
                "currency",
                "rate_snapshot",
                "reserved_micro_company",
                "reserved_micro_usd",
                "run_id",
                "service",
                "source",
                "step_run_id",
                "units",
            ];
            3
        ]
    );
    assert_eq!(of("service_call.sent"), vec![vec!["run_id"]; 2]);
    assert_eq!(
        of("service_call.settled"),
        vec![
            vec![
                "at_reservation",
                "currency",
                "excess_micro_company",
                "excess_micro_usd",
                "run_id",
                "settled_micro_company",
                "settled_micro_usd",
                "units",
            ];
            2
        ]
    );
    assert_eq!(of("service_call.released"), vec![vec!["run_id"]; 1]);
    assert_eq!(reader.verify_audit_chain().unwrap(), None);
}

/// The service's error words are the page's: they reach the ingest report
/// as untrusted words, and never the money.
#[tokio::test]
async fn a_failed_page_still_counts_what_it_cost() {
    struct Fails;
    impl PageConnector for Fails {
        fn kind(&self) -> &'static str {
            "http-reader"
        }
        fn pages(&self) -> Vec<String> {
            vec![numbered(1)]
        }
        fn most_units(&self, _url: &str) -> Option<u64> {
            Some(3)
        }
        fn read(&self, _url: String, _max_bytes: u64) -> BoxFuture<PageRead> {
            Box::pin(async {
                PageRead {
                    bytes: 0,
                    rows: Err(FetchRefused::Failed("it answered 500".into())),
                    used: Some("1".into()),
                }
            })
        }
    }
    let w = project("", None, None);
    let opened = w.env.open();
    let paid = terms(&w).unwrap().unwrap();
    let store = &opened.store;
    let begun = begin_load(store, owner(), &spec(), StopMark::now(store).unwrap()).unwrap();
    let outcome = finish_load(
        store,
        begun,
        &spec(),
        Arc::new(Fails),
        &target(),
        Some(&paid),
    )
    .await
    .unwrap();
    assert_eq!((outcome.status.as_str(), outcome.ask), ("failed", None));
    assert_eq!(rows(&w), [ended("usage", "yes", 3 * CREDIT, CREDIT, 0)]);
    // The same function prices what the writer reserved.
    let cost = service_cost(&paid.price, &paid.money.rate, 3).unwrap();
    assert_eq!(cost.company_micro, rows(&w)[0].reserved);
}
