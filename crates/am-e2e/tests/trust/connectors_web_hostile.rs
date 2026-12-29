//! Story 12.1 trust test (AD-13, AD-39; owner, 2026-12-29): a load meets a
//! hostile page. The page is stopped by the helper's limits in plain words,
//! no row of it is written, and the load goes on to the next page.
//! `rule_14_web_pages.rs` holds the helper's own cases. Written before a
//! Source loads a page.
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

use web::*;

const DEEP: &str = "https://docs.example.org/deep";
const ARTICLE: &str = "https://docs.example.org/article";

/// Loads `whole` with `hostile` as its first page: that page failed with
/// `words`, the second was read.
async fn stopped_then_read(hostile: &str, words: &[&str]) {
    let w = Web::new();
    w.transport.on(DEEP, html(hostile));
    w.transport.on(ARTICLE, html(&page("article.html")));
    let ran = w.load("whole").await;
    assert_eq!(ran.code, 1, "a page failed: {}", ran.all());
    let report = w.report(&ran.run_id());
    assert_eq!(report.len(), 2, "{report:#?}");
    assert_eq!(report[0].outcome, "failed");
    let why = report[0].why.clone().unwrap_or_default();
    for word in words {
        assert!(why.contains(word), "`{word}` in: {why}");
    }
    assert_eq!(report[1].outcome, "read");
    let rows = w.rows("pages", "address");
    assert_eq!(rows.len(), 1, "no row from the stopped page");
    assert_eq!(rows[0].0, ARTICLE);
    assert_eq!(w.env.items(&ran.run_id()).len(), 1, "one Failure item");
}

#[tokio::test]
async fn a_page_nested_too_deep_is_skipped_and_the_next_is_read() {
    let deep = format!("<title>t</title>{}words", "<div>".repeat(5000));
    stopped_then_read(&deep, &["nested", "128"]).await;
}

#[tokio::test]
async fn a_page_past_the_memory_limit_is_skipped_and_the_next_is_read() {
    let large = format!("<table><tr>{}", "<td>a".repeat(6_000_000));
    stopped_then_read(&large, &["memory limit"]).await;
}
