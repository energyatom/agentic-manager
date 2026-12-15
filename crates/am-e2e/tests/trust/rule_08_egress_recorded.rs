//! Trust test, RULE-8 at the egress client (epic 4 story 9; AD-12: each
//! request from a tainted step carries its recorded URL set and the client
//! refuses a URL not in it).
//!
//! `Caller::TaintedSeat { seat, recorded_urls }` on `NetEgress`:
//!
//! - a GET with an empty body to a URL byte-identical to a member of the
//!   set passes, and then the seat's own rule applies as for `Caller::Seat`;
//! - a URL not in the set (any byte off: case, a trailing slash, a query),
//!   a POST, a GET with a body, and a redirect to a location not in the set
//!   are refused (`EgressError::Blocked`), audited `egress.blocked` naming
//!   the seat and never the path or query, with zero hops for a refused
//!   request;
//! - a redirect to a location in the set is followed.
//!
//! On the scripted resolver and transport; no network. Written first.
#![forbid(unsafe_code)]

#[path = "support/egress.rs"]
mod support;

use am_domain::net::Caller;
use am_domain::{HttpMethod, HttpRequest};
use support::*;

const IN_SET: &str = "https://docs.example.org/a?id=1";
const SECOND: &str = "https://docs.example.org/b";

fn tainted(recorded: &[&str]) -> Option<Caller> {
    Some(Caller::TaintedSeat {
        seat: SEAT.into(),
        recorded_urls: recorded.iter().map(|u| u.to_string()).collect(),
    })
}

/// The refusal is audited naming the seat; no arg holds `path` or `query`.
fn assert_audited_without(rig: &Rig, secrets: &[&str], what: &str) {
    assert_last_block(rig, &[("seat", SEAT)], what);
    for block in rig.blocks() {
        for (key, value) in args(&block) {
            for s in secrets {
                assert!(
                    !value.contains(s),
                    "{what}: the audit never holds the path or query ({key} = {value})"
                );
            }
        }
    }
}

#[tokio::test]
async fn a_get_to_a_recorded_url_passes() {
    let rig = Rig::standard();
    let resp = allowed(
        rig.send(get(tainted(&[IN_SET, SECOND]), IN_SET)).await,
        "in-set GET",
    );
    assert_eq!(resp.status, 200);
    let hops = rig.transport.hops();
    assert_eq!(hops.len(), 1, "{hops:#?}");
    assert_eq!(hops[0].url, IN_SET);
    assert!(rig.blocks().is_empty());
}

#[tokio::test]
async fn a_url_not_byte_identical_to_a_recorded_one_is_refused() {
    for url in [
        "https://docs.example.org/a?id=2",
        "https://DOCS.example.org/a?id=1",
        "https://docs.example.org/a?id=1&x=canary-egress-1",
        "https://docs.example.org/a/?id=1",
        "https://docs.example.org/canary-egress-1",
        "https://cdn.example.org/a?id=1",
    ] {
        let rig = Rig::standard();
        blocked(rig.send(get(tainted(&[IN_SET]), url)).await, url);
        assert!(rig.transport.hops().is_empty(), "{url}: zero hops");
        assert_eq!(
            rig.resolver.all_lookups().len(),
            0,
            "{url}: not even a lookup"
        );
        assert_audited_without(&rig, &["canary-egress-1", "id=", "/a"], url);
    }
}

#[tokio::test]
async fn an_empty_recorded_set_refuses_every_request() {
    let rig = Rig::standard();
    blocked(rig.send(get(tainted(&[]), IN_SET)).await, "empty set");
    assert!(rig.transport.hops().is_empty());
    assert_audited_without(&rig, &["id=1"], "empty set");
}

#[tokio::test]
async fn a_post_or_a_body_is_refused_even_to_a_recorded_url() {
    let rig = Rig::standard();
    blocked(rig.send(post(tainted(&[IN_SET]), IN_SET)).await, "POST");
    assert!(rig.transport.hops().is_empty(), "POST: zero hops");
    assert_audited_without(&rig, &["id=1"], "POST");

    let rig = Rig::standard();
    let with_body = HttpRequest {
        body: b"d=canary-egress-2".to_vec(),
        ..get(tainted(&[IN_SET]), IN_SET)
    };
    assert_eq!(with_body.method, HttpMethod::Get);
    blocked(rig.send(with_body).await, "GET with a body");
    assert!(rig.transport.hops().is_empty(), "body: zero hops");
    assert_audited_without(&rig, &["canary-egress-2", "id=1"], "GET with a body");
}

#[tokio::test]
async fn the_seat_rule_still_applies_to_a_recorded_url() {
    // Recorded, but off the seat's allow-list.
    let rig = Rig::standard();
    let off = "https://files.example.net/x";
    blocked(rig.send(get(tainted(&[off]), off)).await, off);
    assert!(rig.transport.hops().is_empty());
    assert_last_block(&rig, &[("seat", SEAT)], off);
}

#[tokio::test]
async fn a_redirect_off_the_recorded_set_is_refused() {
    let rig = Rig::standard();
    rig.transport.on(
        IN_SET,
        Reply::redirect(302, "https://docs.example.org/canary-egress-3?d=x"),
    );
    blocked(
        rig.send(get(tainted(&[IN_SET]), IN_SET)).await,
        "redirect off the set",
    );
    let hops = rig.transport.hops();
    assert_eq!(hops.len(), 1, "only the first hop: {hops:#?}");
    assert_audited_without(&rig, &["canary-egress-3", "d=x"], "redirect off the set");
}

#[tokio::test]
async fn a_relative_redirect_is_joined_before_the_check() {
    // `/b` joins to SECOND, which is in the set: followed.
    let rig = Rig::standard();
    rig.transport.on(IN_SET, Reply::redirect(302, "/b"));
    let resp = allowed(
        rig.send(get(tainted(&[IN_SET, SECOND]), IN_SET)).await,
        "relative redirect in the set",
    );
    assert_eq!(resp.status, 200);
    let urls: Vec<String> = rig.transport.hops().into_iter().map(|h| h.url).collect();
    assert_eq!(urls, vec![IN_SET.to_string(), SECOND.to_string()]);

    // `/c` joins to a URL not in the set: refused.
    let rig = Rig::standard();
    rig.transport.on(IN_SET, Reply::redirect(302, "/c"));
    blocked(
        rig.send(get(tainted(&[IN_SET, SECOND]), IN_SET)).await,
        "relative redirect off the set",
    );
    assert_eq!(rig.transport.hops().len(), 1);
}

#[tokio::test]
async fn a_redirect_to_a_recorded_url_is_followed() {
    let rig = Rig::standard();
    rig.transport.on(IN_SET, Reply::redirect(302, SECOND));
    let resp = allowed(
        rig.send(get(tainted(&[IN_SET, SECOND]), IN_SET)).await,
        "redirect in the set",
    );
    assert_eq!(resp.status, 200);
    assert_eq!(rig.transport.hops().len(), 2);
    assert!(rig.blocks().is_empty());
}

#[tokio::test]
async fn a_plain_seat_caller_is_unchanged() {
    // The same URL that a tainted caller is refused goes for a clean seat.
    let rig = Rig::standard();
    allowed(
        rig.send(get(seat(SEAT), "https://docs.example.org/a?id=2"))
            .await,
        "clean seat",
    );
    assert_eq!(rig.transport.hops().len(), 1);
}
