//! Story 12.1 trust test (AD-39, AD-12): robots.txt and the owner seat's
//! hosts decide before a page is asked for.
//!
//! - A URL robots.txt disallows, and every URL of a host whose robots.txt
//!   answers 503, get zero page requests and are reported as skipped.
//! - A redirect is followed only to a URL robots.txt allows and the seat
//!   may reach.
//! - A host outside the owner seat's list gets zero requests, robots.txt
//!   included, and the refusal is audited.
//!
//! am-net's real client over the scripted transport; no network. Written
//! before the Fetcher exists.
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

use egress::Reply;
use web::*;

const PRIVATE: &str = "https://docs.example.org/private/list";

fn audit_lines(w: &Web, action: &str) -> Vec<String> {
    let mut out = Vec::new();
    w.env.reader().export_audit_jsonl(&mut out).unwrap();
    String::from_utf8(out)
        .unwrap()
        .lines()
        .filter(|l| l.contains(&format!("\"{action}\"")))
        .map(String::from)
        .collect()
}

#[tokio::test]
async fn a_disallowed_url_and_a_host_with_a_503_get_no_page_request() {
    let w = Web::new();
    w.transport.on(
        DOCS_ROBOTS,
        Reply::ok("User-agent: AgenticManager\nDisallow: /private/\n"),
    );
    w.transport.on(CDN_ROBOTS, status(503));
    w.transport.on(LIST, html(&page("listing.html")));
    // Answers that would load rows if they were ever asked for.
    w.transport.on(PRIVATE, html(&page("listing.html")));
    w.transport.on(CDN_LIST, html(&page("listing.html")));

    let ran = w.load("several").await;
    assert_eq!(ran.code, 0, "{}", ran.all());
    assert_eq!(
        w.requested(),
        vec![DOCS_ROBOTS, CDN_ROBOTS, LIST],
        "each robots.txt once, and only the allowed page"
    );
    let report = w.report(&ran.run_id());
    let outcomes: Vec<(&str, &str)> = report
        .iter()
        .map(|p| (p.url.as_str(), p.outcome.as_str()))
        .collect();
    assert_eq!(
        outcomes,
        vec![(PRIVATE, "skipped"), (CDN_LIST, "skipped"), (LIST, "read")]
    );
    for p in &report[..2] {
        assert!(
            p.why.as_deref().unwrap_or_default().contains("robots.txt"),
            "{p:?}"
        );
    }
    assert!(ran.out.contains("2 skipped"), "{}", ran.out);
    assert_eq!(w.rows("entries", "ref").len(), 3);
}

/// The product names itself, honestly, on every request.
#[tokio::test]
async fn every_request_carries_the_product_user_agent() {
    let w = Web::new();
    w.transport.on(LIST, html(&page("listing.html")));
    assert_eq!(w.load("listing").await.code, 0);
    let hops = w.transport.hops();
    assert_eq!(hops.len(), 2);
    for hop in hops {
        let agent = hop.header("user-agent").expect("a user agent");
        assert!(agent.starts_with("AgenticManager/"), "{agent}");
        assert!(!agent.contains("Mozilla"), "{agent}");
        assert!(!hop.carries_a_credential());
    }
}

/// A redirect is a new request: its own robots.txt check and its own host.
#[tokio::test]
async fn a_redirect_is_checked_like_any_page() {
    // To a disallowed URL on the same host: not requested, skipped.
    let w = Web::new();
    w.transport.on(
        DOCS_ROBOTS,
        Reply::ok("User-agent: *\nDisallow: /private/\n"),
    );
    w.transport.on(LIST, Reply::redirect(302, PRIVATE));
    w.transport.on(PRIVATE, html(&page("listing.html")));
    let ran = w.load("listing").await;
    assert_eq!(ran.code, 0, "{}", ran.all());
    assert_eq!(w.requested(), vec![DOCS_ROBOTS, LIST]);
    assert_eq!(w.report(&ran.run_id())[0].outcome, "skipped");
    assert!(w.rows("entries", "ref").is_empty());

    // To another host of the seat: that host's robots.txt is read first.
    let w = Web::new();
    w.transport
        .on(CDN_ROBOTS, Reply::ok("User-agent: *\nDisallow: /\n"));
    w.transport.on(LIST, Reply::redirect(302, CDN_LIST));
    let ran = w.load("listing").await;
    assert_eq!(ran.code, 0, "{}", ran.all());
    assert_eq!(w.requested(), vec![DOCS_ROBOTS, LIST, CDN_ROBOTS]);

    // To a host the seat may not reach: refused, audited, no request.
    let w = Web::new();
    w.transport
        .on(LIST, Reply::redirect(302, "https://files.example.net/list"));
    let ran = w.load("listing").await;
    assert_eq!(ran.code, 1, "{}", ran.all());
    assert_eq!(w.requested(), vec![DOCS_ROBOTS, LIST]);
    assert_eq!(w.report(&ran.run_id())[0].outcome, "failed");
    assert!(!audit_lines(&w, "egress.blocked").is_empty());
}

#[tokio::test]
async fn a_host_outside_the_seats_list_gets_no_request_and_is_audited() {
    let w = Web::new();
    let ran = w.load("outside").await;
    assert_eq!(ran.code, 1, "{}", ran.all());
    assert!(
        w.requested().is_empty(),
        "zero requests, robots.txt included: {:?}",
        w.requested()
    );
    let blocked = audit_lines(&w, "egress.blocked");
    assert_eq!(blocked.len(), 1, "{blocked:#?}");
    assert!(blocked[0].contains("files.example.net"), "{blocked:#?}");
    assert!(blocked[0].contains("keeper"), "{blocked:#?}");
    assert!(w.rows("entries", "ref").is_empty());
    let report = &w.report(&ran.run_id())[0];
    assert_eq!(report.outcome, "failed");
    assert!(
        report
            .why
            .as_deref()
            .unwrap_or_default()
            .contains("allowed hosts"),
        "{report:?}"
    );
    assert_eq!(w.env.items(&ran.run_id()).len(), 1);
}
