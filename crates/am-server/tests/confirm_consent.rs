//! Story 5.44 (R10; AD-15, DR-527): taking a widening's confirm token gives
//! the consent, for exactly the list the token was issued for, or nothing.
//! The registry is private to am-server, so this test compiles its file (and
//! the one it uses) as its own modules. Written before `issue_widening` and
//! `take_widening` exist.
#![forbid(unsafe_code)]

#[allow(dead_code)]
#[path = "../src/confirm.rs"]
mod confirm;
#[allow(dead_code)]
#[path = "../src/secret.rs"]
mod secret;

use am_domain::widening::{Widening, WideningKind};
use confirm::{Registry, Request};
use jiff::Timestamp;
use tokio::sync::mpsc::UnboundedReceiver;

const ITEM: &str = "seat-access:scout";
const DECISION: &str = "changes at aa11";

fn at(s: i64) -> Timestamp {
    Timestamp::from_second(1_800_000_000 + s).unwrap()
}

fn cap(sentence: &str) -> Widening {
    Widening {
        kind: WideningKind::CapRaised,
        file: "seats/scout.md".into(),
        subject: "scout".into(),
        value: "per_run".into(),
        sentence: sentence.into(),
    }
}

fn host() -> Widening {
    Widening {
        kind: WideningKind::HostAdded,
        file: "seats/scout.md".into(),
        subject: "scout".into(),
        value: "site-a.example".into(),
        sentence: "Lets seat scout read site-a.example.".into(),
    }
}

fn shown() -> Vec<Widening> {
    vec![cap("Raises the cap to 3."), host()]
}

fn req<'a>(sid: &'a str, item: &'a str, decision: &'a str) -> Request<'a> {
    Request {
        sid,
        item_id: item,
        decision,
        amount: 0,
    }
}

fn asked() -> Request<'static> {
    req("s", ITEM, DECISION)
}

/// The registry with the session `s` on one open socket.
struct Rig {
    r: Registry,
    conn: u64,
    rx: UnboundedReceiver<String>,
}

impl Rig {
    fn new() -> Rig {
        let mut r = Registry::default();
        let (conn, rx) = r.register("s");
        Rig { r, conn, rx }
    }

    /// The token the socket was sent.
    fn sent(&mut self) -> String {
        let frame: serde_json::Value = serde_json::from_str(&self.rx.try_recv().unwrap()).unwrap();
        frame["data"]["token"].as_str().unwrap().to_string()
    }

    /// A token for the widenings `list`, issued at second 0.
    fn widening(&mut self, list: &[Widening]) -> String {
        self.r.issue_widening(&asked(), list, at(0)).unwrap();
        self.sent()
    }
}

#[test]
fn a_taken_token_gives_the_consent_to_its_own_list_once() {
    let mut rig = Rig::new();
    let token = rig.widening(&shown());
    let consent = rig
        .r
        .take_widening(&token, &asked(), &shown(), at(120))
        .expect("taken at two minutes");
    assert!(consent.covers(&shown()));
    assert!(!consent.covers(&shown()[..1]), "not a part of the list");
    let mut more = shown();
    more.push(cap("Raises the cap to 4."));
    assert!(!consent.covers(&more), "not a longer list");
    assert!(!consent.covers(&[cap("Raises the cap to 300."), host()]));
    assert!(
        rig.r
            .take_widening(&token, &asked(), &shown(), at(120))
            .is_none(),
        "one use"
    );
}

/// A Proposal that widens nothing takes a token too: its consent covers no
/// widening at all.
#[test]
fn an_empty_list_gives_a_consent_to_nothing() {
    let mut rig = Rig::new();
    let token = rig.widening(&[]);
    let consent = rig
        .r
        .take_widening(&token, &asked(), &[], at(1))
        .expect("taken");
    assert!(consent.covers(&[]));
    assert!(!consent.covers(&[host()]));
}

#[test]
fn another_list_gives_no_consent_and_uses_the_token_up() {
    let mut longer = shown();
    longer.push(cap("Raises the cap to 4."));
    let mut turned = shown();
    turned.reverse();
    for (what, list) in [
        ("one widening less", shown()[..1].to_vec()),
        ("one more", longer),
        (
            "another amount",
            vec![cap("Raises the cap to 300."), host()],
        ),
        ("another order", turned),
        ("none", Vec::new()),
    ] {
        let mut rig = Rig::new();
        let token = rig.widening(&shown());
        assert!(
            rig.r
                .take_widening(&token, &asked(), &list, at(1))
                .is_none(),
            "{what}"
        );
        assert!(
            rig.r
                .take_widening(&token, &asked(), &shown(), at(1))
                .is_none(),
            "{what}: used up"
        );
    }
}

#[test]
fn a_token_of_another_request_or_too_old_gives_no_consent_and_is_used_up() {
    for (what, request, second) in [
        ("another session", req("t", ITEM, DECISION), 1),
        ("another item", req("s", "seat-access:lead", DECISION), 1),
        ("another decision", req("s", ITEM, "changes at bb22"), 1),
        ("expired", asked(), 121),
        ("before it was issued", asked(), -1),
    ] {
        let mut rig = Rig::new();
        let _other = rig.r.register("t");
        let token = rig.widening(&shown());
        assert!(
            rig.r
                .take_widening(&token, &request, &shown(), at(second))
                .is_none(),
            "{what}"
        );
        assert!(
            rig.r
                .take_widening(&token, &asked(), &shown(), at(1))
                .is_none(),
            "{what}: used up"
        );
    }
}

#[test]
fn a_wrong_token_or_a_closed_socket_gives_no_consent() {
    let mut rig = Rig::new();
    let token = rig.widening(&shown());
    assert!(
        rig.r
            .take_widening("made-up", &asked(), &shown(), at(1))
            .is_none()
    );
    rig.r.unregister(rig.conn);
    let _again = rig.r.register("s");
    assert!(
        rig.r
            .take_widening(&token, &asked(), &shown(), at(1))
            .is_none(),
        "its socket closed"
    );

    // The receiving end is gone, though nothing has unregistered it yet.
    let mut rig = Rig::new();
    let token = rig.widening(&shown());
    drop(rig.rx);
    assert!(
        rig.r
            .take_widening(&token, &asked(), &shown(), at(1))
            .is_none(),
        "its socket hung up"
    );
}

/// The yes or no of the other routes and a widening's consent are two
/// things: neither token stands in for the other, and each try uses it up.
#[test]
fn a_plain_token_and_a_widening_token_are_not_exchanged() {
    for list in [shown(), Vec::new()] {
        let mut rig = Rig::new();
        rig.r.issue(&asked(), at(0)).unwrap();
        let plain = rig.sent();
        assert!(
            rig.r
                .take_widening(&plain, &asked(), &list, at(1))
                .is_none()
        );
        assert!(!rig.r.take(&plain, &asked(), at(1)), "used up");

        let token = rig.widening(&list);
        assert!(!rig.r.take(&token, &asked(), at(1)));
        assert!(
            rig.r
                .take_widening(&token, &asked(), &list, at(1))
                .is_none(),
            "used up"
        );
    }
}
