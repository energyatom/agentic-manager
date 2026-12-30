//! Story 12.2 trust test (AD-39; DR-530): a load stops at the Source's page
//! and byte budgets, says which one stopped it, and the next load goes on
//! with the pages that were not asked for. A stop at a budget is no failure.
//!
//! am-net's real client over the scripted transport; no network. Written
//! before the load runner names its stop.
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

use am_app::web_sources::ProjectSources;
use am_server::SourceDesk;
use web::*;

fn pages(numbers: &[usize]) -> Vec<String> {
    numbers.iter().map(|n| numbered(*n)).collect()
}

#[tokio::test]
async fn a_five_page_budget_makes_five_requests_and_says_so() {
    let w = Web::new();
    w.add_source("many", 20, "  max_items_per_load: 5\n");
    let ran = w.load("many").await;
    assert_eq!(ran.code, 0, "a budget is no failure: {}", ran.all());
    assert_eq!(w.pages_requested(), pages(&[1, 2, 3, 4, 5]));
    assert!(ran.out.contains("5 read"), "{}", ran.out);
    assert!(ran.out.contains("15 pages left"), "{}", ran.out);
    assert!(
        ran.out.contains("Stopped at the 5-page budget"),
        "{}",
        ran.out
    );
    assert!(w.env.items(&ran.run_id()).is_empty(), "no Inbox item");

    // The terminal's status and the app's list say it too.
    let status = w.sources(&["status", "many"]).await;
    assert!(
        status.out.contains("Stopped at the 5-page budget"),
        "{}",
        status.out
    );
    let opened = w.env.open();
    let desk = ProjectSources::new(
        w.env.places.clone(),
        w.env.root.clone(),
        Arc::new(opened.store.handle()),
        egress_over(&w.transport),
    );
    let listed = serde_json::to_value(desk.list().unwrap()).unwrap();
    let many = listed
        .as_array()
        .unwrap()
        .iter()
        .find(|s| s["id"] == "many")
        .unwrap();
    assert_eq!(
        many["lastLoad"]["stopped"], "Stopped at the 5-page budget",
        "{many}"
    );
    assert_eq!(many["lastLoad"]["status"], "succeeded");
}

#[tokio::test]
async fn the_next_load_goes_on_after_the_page_budget() {
    let w = Web::new();
    w.add_source("many", 5, "  max_items_per_load: 2\n");
    for expected in [&[1, 2][..], &[3, 4], &[5, 1], &[2, 3]] {
        let before = w.pages_requested().len();
        let ran = w.load("many").await;
        assert_eq!(ran.code, 0, "{}", ran.all());
        assert_eq!(w.pages_requested()[before..], pages(expected));
    }
}

/// A page that failed waits its turn like the others, so it never keeps the
/// rest from being read; a page put in the list is asked for first.
#[tokio::test]
async fn a_failed_page_waits_its_turn_and_a_new_page_comes_first() {
    let w = Web::new();
    w.add_source("many", 3, "  max_items_per_load: 1\n");
    w.transport.on(&numbered(1), status(500));
    let ran = w.load("many").await;
    assert_eq!(ran.code, 1, "{}", ran.all());
    assert_eq!(w.load("many").await.code, 0);
    assert_eq!(w.pages_requested(), pages(&[1, 2]));

    w.add_source("many", 4, "  max_items_per_load: 3\n");
    assert_eq!(w.load("many").await.code, 0);
    assert_eq!(w.pages_requested()[2..], pages(&[3, 4, 1]));
}

/// Without a stop every page is read, in the list's order, and no budget is
/// named. A test of the Source always reads the first page of the list.
#[tokio::test]
async fn a_load_within_its_budgets_names_none_and_a_test_reads_the_first_page() {
    let w = Web::new();
    w.add_source("few", 2, "  max_items_per_load: 2\n");
    for _ in 0..2 {
        let ran = w.load("few").await;
        assert_eq!(ran.code, 0, "{}", ran.all());
        assert!(!ran.out.contains("Stopped at"), "{}", ran.out);
    }
    assert_eq!(w.pages_requested(), pages(&[1, 2, 1, 2]));

    w.add_source("few", 2, "  max_items_per_load: 1\n");
    assert_eq!(w.load("few").await.code, 0);
    let tested = w.sources(&["test", "few"]).await;
    assert_eq!(tested.code, 0, "{}", tested.all());
    assert_eq!(w.pages_requested()[4..], pages(&[1, 1]));
}

#[tokio::test]
async fn the_byte_budget_is_named() {
    let w = Web::new();
    w.add_source("many", 3, "  max_bytes_per_load: 1000\n");
    let body = format!("<title>T</title><p>{}", "words ".repeat(500));
    w.transport.on(&numbered(1), html(&body));
    let ran = w.load("many").await;
    assert_eq!(ran.code, 1, "the cut page is reported: {}", ran.all());
    assert_eq!(w.pages_requested(), pages(&[1]));
    assert!(ran.out.contains("2 pages left"), "{}", ran.out);
    assert!(
        ran.out.contains("Stopped at the 1000-byte budget"),
        "{}",
        ran.out
    );
}
