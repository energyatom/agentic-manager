//! Story 12.1 trust test (AD-39, AD-10): `agentic sources load` on an
//! http-reader Source writes the page's mapped rows with provenance and
//! taint and an ingest report; a second load writes nothing when nothing
//! changed and only the changed row when one did; a value of the wrong type
//! rejects its row; `sources test` writes nothing.
//!
//! The pages are the recorded ones in `fixtures/http/web-pages`, served by
//! the scripted transport under am-net's real client and read by the real
//! extract child. Written before the connector exists.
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

use am_domain::{Actor, Taint};
use am_testkit::FakeTerminal;
use serde_json::{Value, json};
use web::*;

fn data(row: &am_store::RowRecord) -> Value {
    serde_json::from_str(&row.data).unwrap()
}

#[tokio::test]
async fn a_load_writes_the_mapped_rows_with_provenance_and_a_report() {
    let w = Web::new();
    w.transport.on(LIST, html(&page("listing.html")));
    let ran = w.load("listing").await;
    assert_eq!(ran.code, 0, "{}", ran.all());

    let rows = w.rows("entries", "ref");
    let got: Vec<Value> = rows.iter().map(|(_, r)| data(r)).collect();
    assert_eq!(
        got,
        vec![
            json!({"ref": "e-1", "title": "First entry", "amount": 10, "link": "https://docs.example.org/entries/1"}),
            json!({"ref": "e-2", "title": "Second entry", "amount": 20, "link": "https://docs.example.org/entries/2"}),
            json!({"ref": "e-3", "title": "Third entry", "link": "https://cdn.example.org/entries/3"}),
        ]
    );
    let sha = drop_rig::sha256(page("listing.html").as_bytes());
    for (_, row) in &rows {
        assert_eq!(row.taint, Taint::Tainted, "{row:?}");
        assert_eq!(row.version, 1);
        let history = w
            .env
            .reader()
            .row_history_of("entries", &row.row_id)
            .unwrap();
        assert_eq!(history.len(), 1);
        assert_eq!(
            history[0].actor,
            Actor::Import {
                source: "source:listing".into()
            }
        );
        let from = w
            .env
            .reader()
            .row_provenance(history[0].seq)
            .unwrap()
            .expect("a loaded row has its provenance");
        assert_eq!(from.source_id, "listing");
        assert_eq!(from.connector, "http-reader");
        assert_eq!(from.url, LIST);
        assert_eq!(from.sha256, sha);
        assert_eq!(from.load_run_id, ran.run_id());
        assert!(!from.fetched_at.is_empty());
    }

    let report = w.report(&ran.run_id());
    assert_eq!(report.len(), 1, "{report:#?}");
    assert_eq!(report[0].outcome, "read");
    assert_eq!(
        (report[0].new, report[0].changed, report[0].unchanged),
        (3, 0, 0)
    );
    assert!(ran.out.contains("1 read"), "{}", ran.out);
    assert!(ran.out.contains("3 new"), "{}", ran.out);

    // Every request is audited with its Source, with no path in it.
    let fetches = w.fetches("listing");
    assert_eq!(fetches.len(), 2, "robots.txt and the page: {fetches:#?}");
    assert_eq!(fetches[0]["kind"], "robots");
    assert_eq!(fetches[1]["kind"], "page");
    for f in &fetches {
        assert_eq!(f["host"], "docs.example.org");
        assert_eq!(f["seat"], "keeper");
        assert!(!format!("{f:?}").contains("/list"), "{f:?}");
    }
}

#[tokio::test]
async fn a_second_load_writes_only_what_changed() {
    let w = Web::new();
    w.transport.on(LIST, html(&page("listing.html")));
    assert_eq!(w.load("listing").await.code, 0);
    let before = w.rows("entries", "ref");

    let again = w.load("listing").await;
    assert_eq!(again.code, 0, "{}", again.all());
    assert_eq!(w.rows("entries", "ref"), before, "zero rows written");
    let report = &w.report(&again.run_id())[0];
    assert_eq!((report.new, report.changed, report.unchanged), (0, 0, 3));

    let changed = page("listing.html").replace("<td>20</td>", "<td>25</td>");
    w.transport.on(LIST, html(&changed));
    let third = w.load("listing").await;
    assert_eq!(third.code, 0, "{}", third.all());
    let after = w.rows("entries", "ref");
    assert_eq!(after[0], before[0]);
    assert_eq!(after[2], before[2]);
    assert_eq!(after[1].1.version, 2);
    assert_eq!(after[1].1.row_id, before[1].1.row_id);
    assert_eq!(data(&after[1].1)["amount"], 25);
    let report = &w.report(&third.run_id())[0];
    assert_eq!((report.new, report.changed, report.unchanged), (0, 1, 2));
}

/// A value of the wrong type is not cleaned: its row is rejected, named by
/// number, column and type, and the value is not repeated.
#[tokio::test]
async fn a_row_with_a_wrong_value_is_rejected_and_the_others_load() {
    let w = Web::new();
    let bad = page("listing.html")
        .replace("<td>10</td>", "<td>about 1,000</td>")
        .replace("<td>e-2</td>", "<td></td>");
    w.transport.on(LIST, html(&bad));
    let ran = w.load("listing").await;
    assert_eq!(ran.code, 0, "{}", ran.all());
    let rows = w.rows("entries", "ref");
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0].0, "e-3");
    let report = &w.report(&ran.run_id())[0];
    assert_eq!((report.new, report.rejected), (1, 2), "{report:#?}");
    assert_eq!(report.reasons.len(), 2);
    assert!(
        report.reasons[0].contains("row 1") && report.reasons[0].contains("`amount`"),
        "{:?}",
        report.reasons
    );
    assert!(
        report.reasons[1].contains("row 2") && report.reasons[1].contains("`ref`"),
        "{:?}",
        report.reasons
    );
    assert!(!ran.all().contains("about 1,000"), "{}", ran.all());
}

/// Two rows of one page with the same key: the first is kept.
#[tokio::test]
async fn a_key_met_twice_is_loaded_once() {
    let w = Web::new();
    let twice = page("listing.html").replace("<td>e-2</td>", "<td>e-1</td>");
    w.transport.on(LIST, html(&twice));
    let ran = w.load("listing").await;
    assert_eq!(ran.code, 0, "{}", ran.all());
    let rows = w.rows("entries", "ref");
    assert_eq!(rows.len(), 2);
    assert_eq!(data(&rows[0].1)["title"], "First entry");
    let report = &w.report(&ran.run_id())[0];
    assert_eq!((report.new, report.duplicate), (2, 1), "{report:#?}");
}

/// A page with none of the mapped columns is a failed page: no row, one
/// Failure item, and the load says what was missing.
#[tokio::test]
async fn a_page_without_the_mapped_columns_fails_in_words() {
    let w = Web::new();
    w.transport.on(LIST, html(&page("article.html")));
    let ran = w.load("listing").await;
    assert_eq!(ran.code, 1, "{}", ran.all());
    assert!(w.rows("entries", "ref").is_empty());
    let report = &w.report(&ran.run_id())[0];
    assert_eq!(report.outcome, "failed");
    let why = report.why.clone().unwrap();
    assert!(why.contains("`Ref`") || why.contains("Ref, Title"), "{why}");
    assert_eq!(w.env.items(&ran.run_id()).len(), 1, "one Failure item");
}

/// A whole page as one row: the page fields.
#[tokio::test]
async fn page_fields_make_one_row_a_page() {
    let w = Web::new();
    let article = "https://docs.example.org/article";
    w.transport.on(article, html(&page("article.html")));
    w.transport
        .on("https://docs.example.org/deep", html(&page("article.html")));
    let ran = w.load("whole").await;
    assert_eq!(ran.code, 0, "{}", ran.all());
    let rows = w.rows("pages", "address");
    assert_eq!(rows.len(), 2);
    let row = data(&rows[0].1);
    assert_eq!(row["address"], article);
    assert_eq!(row["title"], "How the tide tables are made");
    let body = row["body"].as_str().unwrap();
    assert!(body.contains("every six minutes"), "{body}");
    assert!(!body.contains("tracking"), "no script text: {body}");
    assert!(!body.contains("<p>"), "Markdown, not HTML: {body}");
}

/// The Source's byte limit holds over the whole load, for a page that was
/// not kept too: what a page took is taken from the rest.
#[tokio::test]
async fn a_load_never_reads_past_its_bytes() {
    let limited = |limit: u32| {
        let w = Web::new();
        let file = w.env.root.join("sources/whole.yaml");
        let text = std::fs::read_to_string(&file).unwrap();
        std::fs::write(
            &file,
            format!("{text}limits:\n  max_bytes_per_load: {limit}\n"),
        )
        .unwrap();
        w.env.owner_confirms_files();
        let body = format!("<title>T</title><p>{}", "words ".repeat(500));
        w.transport.on("https://docs.example.org/deep", html(&body));
        w.transport
            .on("https://docs.example.org/article", html(&body));
        w
    };
    // The first page alone is over the limit: the second is not asked for.
    let w = limited(1_000);
    let ran = w.load("whole").await;
    assert_eq!(ran.code, 1, "{}", ran.all());
    assert!(ran.out.contains("1 failed"), "{}", ran.out);
    assert!(ran.out.contains("1 pages left"), "{}", ran.out);
    assert_eq!(w.requested().len(), 2, "robots.txt and one page");
    // The second does not fit in what the first left.
    let w = limited(5_000);
    let ran = w.load("whole").await;
    assert_eq!(ran.code, 1, "{}", ran.all());
    assert!(
        ran.out.contains("1 read, 0 skipped, 1 failed"),
        "{}",
        ran.out
    );
    assert!(ran.out.contains("bytes left for this load"), "{}", ran.out);
}

/// The Source's page limit: what is past it is not asked for.
#[tokio::test]
async fn a_load_never_asks_for_more_pages_than_its_limit() {
    let w = Web::new();
    let file = w.env.root.join("sources/whole.yaml");
    let text = std::fs::read_to_string(&file).unwrap();
    std::fs::write(
        &file,
        format!("{text}limits:\n  max_items_per_load: 1\n  max_loads_per_day: 1\n"),
    )
    .unwrap();
    w.env.owner_confirms_files();
    w.transport.on(
        "https://docs.example.org/deep",
        html("<title>T</title><p>Words"),
    );
    let ran = w.load("whole").await;
    assert_eq!(ran.code, 0, "{}", ran.all());
    assert!(ran.out.contains("1 pages left"), "{}", ran.out);
    assert_eq!(w.requested().len(), 2, "robots.txt and one page");
    // One load a day: the second does not start.
    let again = w.load("whole").await;
    assert_eq!(again.code, 1, "{}", again.all());
    assert_eq!(w.requested().len(), 2);
}

/// AD-39: a test reads one page, whatever the Source names.
#[tokio::test]
async fn a_test_reads_one_page() {
    let w = Web::new();
    for page in ["deep", "article"] {
        w.transport.on(
            &format!("https://docs.example.org/{page}"),
            html("<title>T</title><p>Words"),
        );
    }
    let ran = w.sources(&["test", "whole"]).await;
    assert_eq!(ran.code, 0, "{}", ran.all());
    assert_eq!(w.requested().len(), 2, "robots.txt and one page");
    assert!(ran.out.contains("first of 2 pages"), "{}", ran.out);
}

#[tokio::test]
async fn sources_test_writes_nothing() {
    let w = Web::new();
    w.transport.on(LIST, html(&page("listing.html")));
    let ran = w.sources(&["test", "listing"]).await;
    assert_eq!(ran.code, 0, "{}", ran.all());
    assert!(ran.out.contains("3 rows"), "{}", ran.out);
    assert_eq!(w.requested().len(), 2, "it really reads the page");
    let r = w.env.reader();
    assert!(r.table_rows_of("entries").unwrap().is_empty());
    assert!(r.source_records("listing").unwrap().is_empty());
    assert!(r.source_items("listing").unwrap().is_empty());
    assert!(r.load_runs("listing").unwrap().is_empty(), "no run either");
    assert_eq!(w.fetches("listing").len(), 2, "its requests are audited");

    // After a load, a test of a changed page changes nothing either.
    assert_eq!(w.load("listing").await.code, 0);
    let (rows, items) = (
        w.rows("entries", "ref"),
        w.env.reader().source_items("listing").unwrap(),
    );
    w.transport.on(
        LIST,
        html(&page("listing.html").replace("<td>20</td>", "<td>25</td>")),
    );
    assert_eq!(w.sources(&["test", "listing"]).await.code, 0);
    assert_eq!(w.rows("entries", "ref"), rows);
    assert_eq!(w.env.reader().source_items("listing").unwrap(), items);
}

#[tokio::test]
async fn list_and_status_read_the_project_and_make_no_request() {
    let w = Web::new();
    w.transport.on(LIST, html(&page("listing.html")));
    let list = w.sources(&["list"]).await;
    assert_eq!(list.code, 0, "{}", list.all());
    for id in ["listing", "several", "outside", "whole"] {
        assert!(list.out.contains(id), "{}", list.out);
    }
    let never = w.sources(&["status", "listing"]).await;
    assert_eq!(never.code, 0, "{}", never.all());
    assert!(never.out.contains("never loaded"), "{}", never.out);
    assert!(w.requested().is_empty());

    assert_eq!(w.load("listing").await.code, 0);
    let after = w.sources(&["status", "listing"]).await;
    assert!(after.out.contains("3 new"), "{}", after.out);
    let unknown = w.sources(&["status", "nothing"]).await;
    assert_eq!(unknown.code, 1, "{}", unknown.all());
}

/// A load is the owner's decision: without an interactive terminal nothing
/// is requested and nothing is written, for `test` as for `load`.
#[tokio::test]
async fn a_load_and_a_test_need_an_interactive_terminal() {
    let w = Web::new();
    for verb in ["load", "test"] {
        let term = FakeTerminal::piped();
        let ran = w
            .env
            .sources(
                &[verb, "listing"],
                Ok(drop_rig::isolated(&w.env.helper)),
                term,
                egress_over(&w.transport),
            )
            .await;
        assert_eq!(ran.code, 1, "{}", ran.all());
        assert!(ran.err.contains("interactive terminal"), "{}", ran.err);
    }
    assert!(w.requested().is_empty());
    assert!(w.env.reader().load_runs("listing").unwrap().is_empty());
}
