//! Story 12.1 (AD-39, AD-13): the app's own way to a Source's pages,
//! `agentic serve`'s desk behind `/api/v1/sources`: a load answers its run
//! id and goes on; closing the project ends a running load and starts no
//! other; a drop folder is loaded only from a terminal; a page is asked for
//! only once its parser is isolated and the Source file asks for nothing
//! this version cannot do.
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

use std::sync::Arc;
use std::time::Duration;

use am_app::web_sources::ProjectSources;
use am_domain::{Actor, BoxFuture, CleanupPolicy, LoadLimits, PageConnector, PageRead, SourceSpec};
use am_engine::sources::StopMark;
use am_engine::web_load::{TableTarget, begin_load, finish_load};
use am_server::{SourceDesk, SourceRefusal};
use am_store::WriteCommand;
use web::*;

/// The desk over the rig's project, its parser the tests' extract child.
fn desk(w: &Web) -> (ProjectSources, am_app::runtime::Opened) {
    let opened = w.env.open();
    let mut desk = ProjectSources::new(
        w.env.places.clone(),
        w.env.root.clone(),
        Arc::new(opened.store.handle()),
        egress_over(&w.transport),
    );
    desk.parser = Some(Ok(drop_rig::isolated(&w.env.helper)));
    (desk, opened)
}

fn words(refusal: SourceRefusal) -> String {
    match refusal {
        SourceRefusal::Terminal(why) | SourceRefusal::Refused(why) => why,
    }
}

async fn ended(w: &Web, source: &str, run: &str) -> String {
    for _ in 0..600 {
        let runs = w.env.reader().load_runs(source).unwrap();
        let status = runs.iter().find(|r| r.id == run).unwrap().status.clone();
        if status != "running" {
            return status;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    panic!("the load did not end");
}

#[tokio::test]
async fn a_load_from_the_app_answers_its_run_and_goes_on() {
    let w = Web::new();
    w.transport.on(LIST, html(&page("listing.html")));
    let (desk, opened) = desk(&w);

    let tested = desk.test("listing".into()).await.unwrap().unwrap();
    assert_eq!((tested.page.total, tested.named), (3, 1));
    assert!(w.env.reader().load_runs("listing").unwrap().is_empty());

    let run = desk.load("listing".into()).await.unwrap().unwrap();
    assert_eq!(ended(&w, "listing", &run).await, "succeeded");
    assert_eq!(w.rows("entries", "ref").len(), 3);
    let listed = desk.list().unwrap();
    let source = listed.iter().find(|s| s.id == "listing").unwrap();
    let last = source.last_load.as_ref().unwrap();
    assert_eq!(last.run_id, run);
    assert_eq!(last.rows.as_ref().unwrap().new, 3);

    assert!(desk.load("nothing".into()).await.unwrap().is_none());
    assert!(desk.test("nothing".into()).await.unwrap().is_none());

    // While a load of a Source runs, a second one is refused.
    let store = opened.store.handle();
    let mark = StopMark::now(&store).unwrap();
    let _running = begin_load(&store, owner(), &listing(), mark).unwrap();
    let second = desk.load("listing".into()).await.unwrap_err();
    assert!(words(second).contains("did not start"));
}

fn owner() -> Actor {
    Actor::Human {
        person: "owner".into(),
        hat: "Owner".into(),
    }
}

fn listing() -> SourceSpec {
    SourceSpec {
        id: "listing".into(),
        connector: "http-reader".into(),
        owner_seat: "keeper".into(),
        cleanup: CleanupPolicy::Keep,
        table_output: true,
        limits: LoadLimits::default(),
    }
}

/// AD-16: while an outside edit that widens is unconfirmed, neither a load
/// nor a test asks for anything, in the app as on the terminal.
#[tokio::test]
async fn an_unconfirmed_widening_holds_a_load_and_a_test() {
    let w = Web::new();
    w.transport.on(LIST, html(&page("listing.html")));
    let seat = w.env.root.join("seats/keeper.md");
    let text = std::fs::read_to_string(&seat).unwrap();
    let widened = text.replace(
        "allowed_hosts:\n",
        "allowed_hosts:\n  - files.example.net\n",
    );
    assert_ne!(widened, text);
    std::fs::write(&seat, widened).unwrap();
    {
        let (desk, _opened) = desk(&w);
        assert!(desk.load("listing".into()).await.is_err());
        assert!(desk.test("listing".into()).await.is_err());
    }
    assert_eq!(w.load("listing").await.code, 1);
    assert_eq!(w.sources(&["test", "listing"]).await.code, 1);
    assert!(w.requested().is_empty());
    assert!(w.env.reader().load_runs("listing").unwrap().is_empty());
}

/// A connector whose code panics on its first page.
struct Panics;

impl PageConnector for Panics {
    fn kind(&self) -> &'static str {
        "http-reader"
    }
    fn pages(&self) -> Vec<String> {
        vec![LIST.into()]
    }
    fn read(&self, _url: String, _max_bytes: u64) -> BoxFuture<PageRead> {
        Box::pin(async { panic!("canary") })
    }
}

/// A load that breaks ends as failed at once: left running, it would refuse
/// every later load of its Source until the app starts again.
#[tokio::test]
async fn a_load_that_panics_is_ended_as_failed() {
    let w = Web::new();
    let opened = w.env.open();
    let store = opened.store.handle();
    let spec = listing();
    let target = TableTarget {
        table_id: "entries".into(),
        key: "ref".into(),
        columns: vec!["ref".into()],
    };
    let mark = StopMark::now(&store).unwrap();
    let begun = begin_load(&store, owner(), &spec, mark).unwrap();
    let run = begun.run_id.clone();
    let ended =
        tokio::spawn(
            async move { finish_load(&store, begun, &spec, Arc::new(Panics), &target).await },
        )
        .await;
    assert!(ended.is_err(), "the panic is not hidden");
    let runs = w.env.reader().load_runs("listing").unwrap();
    assert_eq!(
        (runs[0].id.as_str(), runs[0].status.as_str()),
        (run.as_str(), "failed")
    );
}

/// A load that was interrupted after a page says what it had stored.
#[tokio::test]
async fn an_interrupted_loads_counts_are_its_report() {
    let w = Web::new();
    for page in ["deep", "article"] {
        w.transport.on(
            &format!("https://docs.example.org/{page}"),
            html("<title>T</title><p>Words"),
        );
    }
    let (desk, _opened) = desk(&w);
    let run = desk.load("whole".into()).await.unwrap().unwrap();
    for _ in 0..600 {
        if !w.report(&run).is_empty() {
            break;
        }
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    // The second page waits its second.
    desk.close().await;
    let listed = desk.list().unwrap();
    let last = listed.iter().find(|s| s.id == "whole").unwrap();
    let last = last.last_load.as_ref().unwrap();
    assert_eq!((last.status.as_str(), last.loaded), ("failed", 1));
    assert_eq!(last.rows.as_ref().unwrap().new, 1);
    assert_eq!(last.left, None, "how many were left is not known");
}

/// AD-20: Stop everything ends a load that runs; the load a person starts
/// afterwards, while the stop holds, runs.
#[tokio::test]
async fn stop_everything_ends_a_running_load() {
    let w = Web::new();
    // Its first page waits this long, so the load runs on until it is ended.
    let robots = egress::Reply::ok("User-agent: *\nCrawl-delay: 50");
    w.transport.on(DOCS_ROBOTS, robots);
    let (desk, opened) = desk(&w);
    let run = desk.load("whole".into()).await.unwrap().unwrap();
    let stop = WriteCommand::SetGlobalStop { nonce: None };
    opened.store.writer().exec(owner(), stop).unwrap();
    assert_eq!(ended(&w, "whole", &run).await, "failed");
    let pages = |w: &Web| w.requested().iter().any(|u| !u.ends_with("/robots.txt"));
    assert!(!pages(&w), "{:?}", w.requested());

    let run = desk.load("whole".into()).await.unwrap().unwrap();
    tokio::time::sleep(Duration::from_millis(1_500)).await;
    let runs = w.env.reader().load_runs("whole").unwrap();
    let status = &runs.iter().find(|r| r.id == run).unwrap().status;
    assert_eq!(status, "running");
    desk.close().await;
}

/// AD-20: and a running test, which has no run to end.
#[tokio::test]
async fn stop_everything_ends_a_running_test() {
    let w = Web::new();
    w.transport.on(LIST, html(&page("listing.html")));
    // Its page waits this long after robots.txt.
    let robots = egress::Reply::ok("User-agent: *\nCrawl-delay: 50");
    w.transport.on(DOCS_ROBOTS, robots);
    let (desk, opened) = desk(&w);
    let test = tokio::spawn(desk.test("listing".into()));
    for _ in 0..600 {
        if !w.requested().is_empty() {
            break;
        }
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    let stop = WriteCommand::SetGlobalStop { nonce: None };
    opened.store.writer().exec(owner(), stop).unwrap();
    let refusal = words(test.await.unwrap().expect_err("the test is ended"));
    assert!(refusal.contains("Stop everything was pressed"), "{refusal}");
    assert_eq!(w.requested(), [DOCS_ROBOTS]);
}

/// The page waits a second after its host's robots.txt, so the load is
/// still running when the project closes.
#[tokio::test]
async fn closing_the_project_ends_a_running_load_and_starts_no_other() {
    let w = Web::new();
    w.transport.on(LIST, html(&page("listing.html")));
    let (desk, _opened) = desk(&w);
    let run = desk.load("listing".into()).await.unwrap().unwrap();
    desk.close().await;
    let runs = w.env.reader().load_runs("listing").unwrap();
    assert_eq!(runs.iter().find(|r| r.id == run).unwrap().status, "failed");
    let asked = w.requested().len();

    let refused = desk.load("listing".into()).await.unwrap_err();
    assert!(words(refused).contains("closing"));
    assert_eq!(w.env.reader().load_runs("listing").unwrap().len(), 1);
    tokio::time::sleep(Duration::from_millis(1500)).await;
    assert_eq!(w.requested().len(), asked, "nothing goes on");
    assert!(w.rows("entries", "ref").is_empty());
}

#[tokio::test]
async fn a_parser_that_is_not_isolated_means_no_request() {
    let w = Web::new();
    w.transport.on(LIST, html(&page("listing.html")));
    let (mut desk, _opened) = desk(&w);
    // A failed self-test, and a missing helper: each platform's own words.
    let refusals = [
        format!("{} (the canary was read)", am_app::extract::PAUSED),
        "the text extractor is missing; text extraction is off".to_string(),
    ];
    for refusal in refusals {
        desk.parser = Some(Err(refusal.clone()));
        let why = words(desk.load("listing".into()).await.unwrap_err());
        assert!(why.starts_with(&refusal), "{why}");
        assert!(why.ends_with("Nothing was loaded"), "{why}");
        let why = words(desk.test("listing".into()).await.unwrap_err());
        assert!(why.starts_with(&refusal), "{why}");
    }
    // The real check: this test's own binary has no helper beside it, which
    // macOS and Linux say in different words.
    desk.parser = None;
    let why = words(desk.load("listing".into()).await.unwrap_err());
    if cfg!(target_os = "macos") {
        // The sandbox self-test cannot pass: the Doctor's sentence.
        assert!(why.starts_with(am_app::extract::PAUSED), "{why}");
    } else {
        // No sandbox to test: the helper beside the binary is not there.
        assert!(why.starts_with("the text extractor "), "{why}");
        assert!(why.contains(" is missing; "), "{why}");
    }
    assert!(why.ends_with("Nothing was loaded"), "{why}");
    assert!(w.requested().is_empty());
    assert!(w.env.reader().load_runs("listing").unwrap().is_empty());
}

/// Each field this version cannot honour refuses the load, on the terminal
/// as in the app: none is passed over.
#[tokio::test]
async fn a_field_this_version_cannot_honour_refuses_the_load() {
    for (line, says) in [
        ("render: true\n", "render"),
        ("scope_include", "scope.include"),
    ] {
        let w = Web::new();
        w.transport.on(LIST, html(&page("listing.html")));
        let file = w.env.root.join("sources/listing.yaml");
        let text = std::fs::read_to_string(&file).unwrap();
        let edited = if line == "scope_include" {
            text.replace("scope:\n", "scope:\n  include: [\"/list\"]\n")
        } else {
            format!("{text}{line}")
        };
        assert_ne!(edited, text);
        std::fs::write(&file, edited).unwrap();
        w.env.owner_confirms_files();
        let ran = w.load("listing").await;
        assert_eq!(ran.code, 1, "{}", ran.all());
        assert!(ran.err.contains(says), "{}", ran.err);
        assert!(w.requested().is_empty());
        assert!(w.env.reader().load_runs("listing").unwrap().is_empty());
    }
}

#[tokio::test]
async fn a_drop_folder_is_loaded_from_a_terminal_only() {
    let env = drop_rig::Env::confirmed();
    let opened = env.open();
    let desk = ProjectSources::new(
        env.places.clone(),
        env.root.clone(),
        Arc::new(opened.store.handle()),
        drop_rig::no_network(),
    );
    assert!(matches!(
        desk.load("drops".into()).await,
        Err(SourceRefusal::Terminal(_))
    ));
    assert!(env.reader().load_runs("drops").unwrap().is_empty());
}
