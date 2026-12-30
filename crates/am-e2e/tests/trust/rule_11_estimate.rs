//! Trust test, RULE-11 (epic org-seats-ui story 7; R12; AD-9, AD-14): the
//! estimate a person sees before a run, through `GET /api/v1/workflows`.
//!
//! - It is a range that reads "no history" until three runs exist, then
//!   counts them; a seat's model change shows in it within 300 ms.
//! - A top above what a cap leaves is said, and nothing is written: not the
//!   cap's file, not the store, and no provider is asked.
//! - After a run the list holds what it was estimated at and what it cost.
//!
//! The `costs` fixture's prices are fake: 3.00 and 15.00 USD per million
//! tokens, 0.92 EUR per USD. FakeLlm only; no network beyond 127.0.0.1.
//! Written before the API exists.
#![forbid(unsafe_code)]

#[path = "../engine/support/mod.rs"]
mod support;

#[path = "support/server.rs"]
mod server;

use std::path::Path;
use std::sync::Arc;
use std::time::{Duration, Instant};

use am_api::WorkflowDto;
use am_config::ModelRef;
use am_domain::LlmProvider;
use am_server::{AppState, FixtureRoute, bind, router_with_fixture, serve_router};
use am_store::Store;
use am_testkit::{FakeClock, FakeLlm, ScriptedTurn};
use server::{TOKEN_HEADER, raw, req};
use support::{CLOCK, Cli, Providers, cli, journal};

const WORKFLOWS: &str = "/api/v1/workflows";

/// `fixtures/accounts/costs.yaml` as this Mac's Accounts file (owner-only).
fn with_costs_accounts(cli: &Cli) {
    use std::os::unix::fs::PermissionsExt;
    let dir = cli.places.user.dir().to_path_buf();
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::set_permissions(&dir, std::fs::Permissions::from_mode(0o700)).unwrap();
    let path = cli.places.user.accounts_file();
    let bytes = std::fs::read(am_testkit::fixture("accounts/costs.yaml")).unwrap();
    std::fs::write(&path, bytes).unwrap();
    std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o600)).unwrap();
}

/// Each seat's call reports 1,200 tokens in and 90 out: 4,554 micro-EUR on
/// the cloud Account.
fn providers() -> Providers {
    Arc::new(move |_: &ModelRef| {
        Ok(Arc::new(FakeLlm::new(vec![
            ScriptedTurn::text("A line.").usage(1_200, 90),
        ])) as Arc<dyn LlmProvider>)
    })
}

struct Page {
    port: u16,
    token: String,
}

/// The owner allows the project's calls to go where `cloud` sends them.
fn allow_cloud(store: &Store, root: &Path) {
    let approval = am_store::GrantApproval {
        reason: am_store::GrantReason::Reload,
        files: am_config::grant_files(root),
        outside_edits: Vec::new(),
        widened: Vec::new(),
    };
    let cloud = am_store::ApprovedDestination {
        account_id: "cloud".into(),
        provider: "anthropic".into(),
        scheme: "https".into(),
        host: "api.anthropic.com".into(),
        port: 443,
        path: String::new(),
    };
    let owner = am_domain::HumanActor::new("owner", "Owner").into();
    store
        .writer()
        .approve_grant_set_with_destinations(owner, approval, vec![cloud])
        .expect("the owner approves");
}

/// A server over the opened project at `root`, with am-app's own source,
/// its cloud Account allowed.
async fn page(cli: &Cli, root: &Path) -> Page {
    let store = Arc::new(Store::open(&cli.db(root)).unwrap());
    allow_cloud(&store, root);
    page_on(cli, root, store).await
}

async fn page_on(cli: &Cli, root: &Path, store: Arc<Store>) -> Page {
    let (listener, port) = bind(0).await.unwrap();
    let state = AppState::builder(port)
        .project_db(cli.db(root))
        .workflow_source(Arc::new(am_app::workflows::ProjectWorkflows::new(
            cli.places.clone(),
            root.to_path_buf(),
            store,
            FakeClock::at(CLOCK),
        )))
        .build();
    let router = router_with_fixture(state.clone(), FixtureRoute::new());
    tokio::spawn(async move {
        let _ = serve_router(listener, router, std::future::pending()).await;
    });
    Page {
        port,
        token: state.cli_token().expose().to_string(),
    }
}

impl Page {
    async fn ask(&self) -> server::Resp {
        let h = vec![
            ("Host", format!("127.0.0.1:{}", self.port)),
            (TOKEN_HEADER, self.token.clone()),
        ];
        raw(self.port, req("GET", WORKFLOWS, &h, "")).await
    }

    async fn pair(&self) -> WorkflowDto {
        let r = self.ask().await;
        assert_eq!(r.status, 200, "{}", r.text());
        let all: Vec<WorkflowDto> = serde_json::from_str(&r.body).unwrap();
        all.into_iter().find(|w| w.id == "pair").expect("pair")
    }
}

fn edit(path: &Path, from: &str, to: &str) {
    let text = std::fs::read_to_string(path).unwrap();
    assert!(text.contains(from), "{from} in {text}");
    std::fs::write(path, text.replace(from, to)).unwrap();
}

async fn ran(cli: &Cli, root: &Path) -> String {
    let done = cli.run(root, "pair", providers()).await;
    assert_eq!(done.code, 0, "{}", done.all());
    done.run_line().0
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn the_estimate_reads_no_history_then_counts_three_runs() {
    let cli = cli();
    with_costs_accounts(&cli);
    let root = cli.copy_of("costs");
    cli.open_confirmed(&root);

    let first = {
        let p = page(&cli, &root).await;
        p.pair().await
    };
    assert_eq!((first.name.as_str(), first.team.as_str()), ("Pair", "core"));
    let e = first.estimate.expect("an estimate");
    assert_eq!((e.based_on_runs, e.currency.as_str()), (0, "EUR"));
    assert!(0 < e.low_micro && e.low_micro < e.high_micro, "{e:?}");
    assert!(first.problem.is_none() && first.cap_warning.is_none());
    assert!(first.last_run.is_none());

    // Another project copy, as a running server holds this one's store.
    let cli = support::cli();
    with_costs_accounts(&cli);
    let root = cli.copy_of("costs");
    let mut last = String::new();
    for _ in 0..3 {
        last = ran(&cli, &root).await;
    }
    let p = page(&cli, &root).await;
    let row = p.pair().await;
    let e = row.estimate.expect("an estimate");
    assert_eq!(e.based_on_runs, 3);
    assert_eq!((e.low_micro, e.high_micro), (4_098, 5_010));

    // The last run: its own estimate (made before it had history), its cost.
    let done = row.last_run.expect("the last run");
    assert_eq!(
        (done.id.as_str(), done.status.as_str()),
        (last.as_str(), "succeeded")
    );
    assert_eq!(done.actual_micro, Some(4_554));
    assert_eq!(done.currency.as_deref(), Some("EUR"));
    let kept = done.estimate.expect("stored at start");
    assert_eq!(kept.based_on_runs, 0);
    assert!(kept.low_micro < kept.high_micro);
    assert!(row.active.is_none());
}

/// Story 12.25: until estimates count service spend, one for a workflow
/// with a paid tool says that it counts model calls only.
#[test]
fn a_workflow_with_a_paid_tool_is_estimated_by_its_model_calls_only() {
    let cli = cli();
    let root = cli.copy_of("costs");
    let only = || {
        let loaded = am_config::load(&root).unwrap();
        let snapshot = loaded.snapshot.expect("it loads");
        am_app::workflows::uses_a_paid_tool(&snapshot, &snapshot.workflows()["pair"])
    };
    assert!(!only());
    let seat = root.join("seats/checker.md");
    let search = |on: bool, provider: &str| {
        format!(
            "team: side\ncapabilities:\n  web_search:\n    on: {on}\n    provider: {provider}\n"
        )
    };
    edit(&seat, "team: side\n", &search(true, "builtin"));
    assert!(!only(), "the built-in provider is free");
    edit(&seat, "provider: builtin", "provider: finder");
    assert!(only());
    edit(&seat, "on: true", "on: false");
    assert!(!only(), "a tool that is off costs nothing");
}

/// The recalculation the line needs in 300 ms, over the wire, with history.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_seats_model_change_moves_the_estimate_within_300_ms() {
    let cli = cli();
    with_costs_accounts(&cli);
    let root = cli.copy_of("costs");
    for _ in 0..3 {
        ran(&cli, &root).await;
    }
    let p = page(&cli, &root).await;
    let before = p.pair().await.estimate.unwrap();
    assert!(before.high_micro > 0);

    let seat = root.join("seats/writer.md");
    edit(&seat, "account: cloud", "account: local-lmstudio");
    edit(&seat, "model: example-large", "model: example-local");
    let asked = Instant::now();
    let after = p.pair().await.estimate.unwrap();
    let took = asked.elapsed();
    assert_eq!((after.low_micro, after.high_micro), (0, 0));
    assert!(took < Duration::from_millis(300), "{took:?}");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_top_above_the_cap_is_said_and_nothing_is_written() {
    let cli = cli();
    with_costs_accounts(&cli);
    let root = cli.copy_of("costs");
    let file = root.join("workflows/pair.yaml");
    edit(&file, "steps:\n", "caps:\n  per_run: 0.01\nsteps:\n");
    cli.open_confirmed(&root);
    let p = page(&cli, &root).await;
    let (bytes, before) = (std::fs::read(&file).unwrap(), journal(&cli.db(&root)));

    let row = p.pair().await;
    assert!(row.estimate.unwrap().high_micro > 10_000);
    let w = row.cap_warning.expect("the warning");
    assert_eq!(w.scope, "run");
    assert_eq!((w.cap_micro, w.left_micro), (10_000, 10_000));
    assert!(row.problem.is_none(), "a warning stops nothing");

    assert_eq!(std::fs::read(&file).unwrap(), bytes, "the cap file");
    let after = journal(&cli.db(&root));
    assert_eq!(after.audit, before.audit);
    assert_eq!(after.runs, before.runs);
}

/// A start would refuse an Account whose destination no person allowed for
/// this project, so the list says so too, with no key read.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_workflow_whose_account_is_not_allowed_says_so() {
    let cli = cli();
    with_costs_accounts(&cli);
    let root = cli.copy_of("costs");
    cli.open_confirmed(&root);
    let store = Arc::new(Store::open(&cli.db(&root)).unwrap());
    let p = page_on(&cli, &root, store.clone()).await;
    let row = p.pair().await;
    let why = row.problem.expect("why");
    assert!(why.contains("Account `cloud`"), "{why}");
    assert!(row.estimate.is_none());

    allow_cloud(&store, &root);
    let row = p.pair().await;
    assert!(row.problem.is_none() && row.estimate.is_some(), "{row:?}");
}

/// A workflow that cannot be planned says why; the others keep theirs. A
/// config that does not load refuses in words.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_workflow_with_no_price_says_why_and_a_broken_config_is_refused() {
    let cli = cli();
    with_costs_accounts(&cli);
    let root = cli.copy_of("costs");
    std::fs::write(
        root.join("workflows/here.yaml"),
        "schema_version: 2\nname: Here\nteam: side\nsteps:\n  - id: only\n    seat: checker\n    instruction: Check it.\n",
    )
    .unwrap();
    edit(
        &root.join("models/prices.yaml"),
        "model: example-large",
        "model: another",
    );
    cli.open_confirmed(&root);
    let p = page(&cli, &root).await;
    let r = p.ask().await;
    let all: Vec<WorkflowDto> = serde_json::from_str(&r.body).unwrap();
    let ids: Vec<&str> = all.iter().map(|w| w.id.as_str()).collect();
    assert_eq!(ids, ["here", "pair"]);
    assert!(all[0].estimate.is_some() && all[0].problem.is_none());
    assert!(all[1].estimate.is_none());
    let why = all[1].problem.as_deref().expect("why");
    assert!(why.contains("example-large"), "{why}");

    std::fs::write(root.join("workflows/pair.yaml"), "steps: 1\n").unwrap();
    let r = p.ask().await;
    assert_eq!(r.status, 409, "{}", r.text());
    assert!(r.body.contains("config-unreadable"), "{}", r.body);
}
