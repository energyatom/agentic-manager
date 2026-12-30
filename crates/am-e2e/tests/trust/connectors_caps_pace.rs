//! Story 12.2 trust test (AD-39; DR-534): at least one second between two
//! requests to a host, also when two processes make them; and no request
//! when the file that says so cannot be used.
//!
//! Each `agentic sources load` and each desk here has its own memory of the
//! hosts, as two processes have. Written before the wait leaves the process.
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
use am_server::{SourceDesk, SourceRefusal};
use web::*;

/// The least time between two requests, in the order they were sent.
fn least_gap(w: &Web) -> Duration {
    let times = w.transport.times();
    assert!(times.len() > 1, "{:?}", w.requested());
    times.windows(2).map(|t| t[1] - t[0]).min().unwrap()
}

#[tokio::test]
async fn a_process_right_after_another_waits_one_second_for_a_host() {
    let w = Web::new();
    w.transport.on(LIST, html(&page("listing.html")));
    for _ in 0..2 {
        let ran = w.load("listing").await;
        assert_eq!(ran.code, 0, "{}", ran.all());
    }
    assert_eq!(w.requested().len(), 4, "robots.txt and the page, twice");
    assert!(
        least_gap(&w) >= Duration::from_secs(1),
        "{:?}",
        least_gap(&w)
    );
}

#[tokio::test]
async fn two_processes_wait_one_second_for_a_host() {
    let (w, other) = (Web::new(), Web::new());
    w.transport.on(LIST, html(&page("listing.html")));
    // Two projects of one Mac: the same app data folder.
    let mut places = other.env.places.clone();
    places.app_data = w.env.places.app_data.clone();
    let (one, two) = (w.env.open(), other.env.open());
    let desk = |places, root: &std::path::Path, store| {
        let mut desk = ProjectSources::new(
            places,
            root.to_path_buf(),
            Arc::new(store),
            egress_over(&w.transport),
        );
        desk.parser = Some(Ok(drop_rig::isolated(&w.env.helper)));
        desk
    };
    let one = desk(w.env.places.clone(), &w.env.root, one.store.handle());
    let two = desk(places, &other.env.root, two.store.handle());
    let (a, b) = tokio::join!(one.test("listing".into()), two.test("listing".into()));
    for tested in [a, b] {
        assert_eq!(tested.unwrap().unwrap().page.outcome, "read");
    }
    assert_eq!(w.requested().len(), 4);
    assert!(
        least_gap(&w) >= Duration::from_secs(1),
        "{:?}",
        least_gap(&w)
    );
}

/// A Source may ask for hours between two pages; another process, which
/// owes one second, does not wait for them.
#[tokio::test]
async fn a_long_wait_does_not_hold_up_another_process() {
    let w = Web::new();
    w.transport.on(LIST, html(&page("listing.html")));
    w.add_source("slow", 2, "  rate_per_host: 3600\n");
    let opened = w.env.open();
    let desk = || {
        let mut desk = ProjectSources::new(
            w.env.places.clone(),
            w.env.root.clone(),
            Arc::new(opened.store.handle()),
            egress_over(&w.transport),
        );
        desk.parser = Some(Ok(drop_rig::isolated(&w.env.helper)));
        desk
    };
    let (slow, quick) = (desk(), desk());
    // Asks for robots.txt, then waits its hour for the page.
    slow.load("slow".into()).await.unwrap().unwrap();
    while w.requested().is_empty() {
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    let tested = quick.test("listing".into()).await.unwrap().unwrap();
    assert_eq!(tested.page.outcome, "read", "{:?}", tested.page.why);
    assert!(
        least_gap(&w) >= Duration::from_secs(1),
        "{:?}",
        least_gap(&w)
    );
    slow.close().await;
}

#[tokio::test]
async fn no_host_file_means_no_request() {
    let w = Web::new();
    w.transport.on(LIST, html(&page("listing.html")));
    let opened = w.env.open();
    let mut desk = ProjectSources::new(
        w.env.places.clone(),
        w.env.root.clone(),
        Arc::new(opened.store.handle()),
        egress_over(&w.transport),
    );
    desk.parser = Some(Ok(drop_rig::isolated(&w.env.helper)));
    // Its folder's name is taken by a file.
    let folder = w.env.places.app_data.join("host-pace");
    std::fs::write(&folder, "").unwrap();
    let tested = match desk.test("listing".into()).await {
        Ok(tested) => tested.unwrap(),
        Err(SourceRefusal::Refused(why) | SourceRefusal::Terminal(why)) => panic!("{why}"),
    };
    assert!(w.requested().is_empty(), "{:?}", w.requested());
    assert_eq!(tested.page.outcome, "failed");
    let why = tested.page.why.unwrap();
    assert!(why.contains("one second between two requests"), "{why}");
    assert!(
        !why.contains("robots.txt"),
        "not the website's doing: {why}"
    );

    // The fault is not kept as an answer of the host.
    std::fs::remove_file(&folder).unwrap();
    let tested = desk.test("listing".into()).await.unwrap().unwrap();
    assert_eq!(tested.page.outcome, "read", "{:?}", tested.page.why);
}

/// What the files are: one a host, only the person's to read, and no host
/// name in them.
#[tokio::test]
async fn a_host_file_is_private_and_names_no_host() {
    use std::os::unix::fs::PermissionsExt;
    let w = Web::new();
    w.transport.on(LIST, html(&page("listing.html")));
    assert_eq!(w.load("listing").await.code, 0);
    let folder = w.env.places.app_data.join("host-pace");
    let mode = |p: &std::path::Path| p.metadata().unwrap().permissions().mode() & 0o777;
    let files: Vec<_> = std::fs::read_dir(&folder)
        .expect("the host files' folder")
        .map(|e| e.unwrap().path())
        .collect();
    assert_eq!(files.len(), 1, "{files:?}");
    assert_eq!(
        files[0].file_name().unwrap().to_str().unwrap(),
        drop_rig::sha256(b"docs.example.org")
    );
    assert_eq!((mode(&folder), mode(&files[0])), (0o700, 0o600));
    let text = std::fs::read_to_string(&files[0]).unwrap();
    assert!(
        text.trim().bytes().all(|b| b.is_ascii_digit()),
        "a time and nothing else: {text}"
    );
}
