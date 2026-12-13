//! Trust test, RULE-11 (epic 4 story 31; DR-327; AD-9, AD-15, AD-28): a
//! Raise once lifts the cap above the one it replaces (story 4.3 refuses
//! anything at or under it), so every Raise once carries its amount typed a
//! second time. Missing, or different, is refused with nothing written: in
//! the writer (every path) and in the API's first call (no token is
//! issued). Typed twice and equal, it raises as before.
//!
//! The API these tests pin (tester, 2026-12-13; the plan's Code Map):
//!
//! ```text
//! am_store::Writer::raise_once(&self, by: HumanActor, item_id: &str, raise_to_micro: i64,
//!     retyped: Option<i64>) -> Result<(), StoreError>
//! am_store::Reader::check_raise_once(&self, item_id: &str, raise_to_micro: i64,
//!     retyped: Option<i64>) -> Result<(), StoreError>
//! am_api::ResolveBody { .., retyped_raise_to_micro: Option<i64> }   // `retypedRaiseToMicro`
//! ```
//!
//! On 3.2's server rig with the project's writer; FakeLlm only. Written
//! before the code exists.
#![forbid(unsafe_code)]

#[path = "support/server.rs"]
mod server;

#[path = "support/inbox.rs"]
mod inbox;

#[path = "../engine/support/mod.rs"]
mod support;

#[path = "support/budget.rs"]
mod budget;

#[path = "support/budget_run.rs"]
mod budget_run;

#[path = "support/confirm.rs"]
mod confirm;

use std::time::Duration;

use am_domain::{Decision, HumanActor};
use confirm::*;
use inbox::{resolve, with_project_writer};
use serde_json::json;
use server::Rig;

const QUIET: Duration = Duration::from_millis(400);

fn person() -> HumanActor {
    HumanActor::new("owner", "Owner")
}

fn item(rig: &Rig, id: &str) -> am_store::InboxItemRow {
    rig.store
        .as_ref()
        .unwrap()
        .reader()
        .unwrap()
        .inbox_item(id)
        .unwrap()
        .unwrap()
}

fn raises(rig: &Rig) -> Vec<am_store::BudgetRaiseRow> {
    rig.store
        .as_ref()
        .unwrap()
        .reader()
        .unwrap()
        .budget_raises()
        .unwrap()
}

fn audit_without_refusals(rig: &Rig) -> Vec<serde_json::Value> {
    support::audit(&rig.store.as_ref().unwrap().reader().unwrap())
        .into_iter()
        .filter(|e| e["action"] != "api.refused")
        .collect()
}

/// The writer refuses a Raise once whose amount is not typed twice, or
/// typed twice differently, in words, writing nothing; typed twice and
/// equal it raises.
#[tokio::test]
async fn the_writer_refuses_a_raise_not_retyped_or_retyped_differently() {
    let rig = with_project_writer().await;
    let (run, ask) = budget_ask_on(&rig, "wf").await;
    let store = rig.store.as_ref().unwrap();
    let before = audit_without_refusals(&rig);

    for retyped in [None, Some(RI + 1), Some(RI - 1), Some(0)] {
        let refused = store
            .writer()
            .raise_once(person(), &ask.id, RI, retyped)
            .expect_err("not retyped to match");
        let words = refused.to_string();
        assert!(words.contains("typed"), "{retyped:?}: {words}");
        assert!(words.contains("nothing was written"), "{words}");
        assert!(
            store
                .reader()
                .unwrap()
                .check_raise_once(&ask.id, RI, retyped)
                .is_err(),
            "the reader's check says the same: {retyped:?}"
        );
        assert_eq!(item(&rig, &ask.id).status, "open");
        assert!(raises(&rig).is_empty());
        assert_eq!(audit_without_refusals(&rig), before, "nothing written");
    }

    store
        .reader()
        .unwrap()
        .check_raise_once(&ask.id, RI, Some(RI))
        .expect("retyped and equal");
    store
        .writer()
        .raise_once(person(), &ask.id, RI, Some(RI))
        .expect("retyped and equal: raised");
    let it = item(&rig, &ask.id);
    assert_eq!(it.decision, Some(Decision::RaiseOnce));
    assert_eq!(raises(&rig).len(), 1);
    let steps = store.reader().unwrap().steps(&run).unwrap();
    assert_eq!(steps[0].status, "running");
}

/// The API's first call of the exchange is refused, no token frame sent
/// and nothing written, unless `retypedRaiseToMicro` equals `raiseToMicro`.
#[tokio::test]
async fn step_one_issues_no_token_unless_the_amount_is_retyped_and_matches() {
    let rig = with_project_writer().await;
    let (_run, ask) = budget_ask_on(&rig, "wf").await;
    let s = rig.sign_in().await;
    let mut ws = rig.events_with_session(&s, None).await;
    let before = audit_without_refusals(&rig);

    let bodies = [
        json!({"decision": "raise_once", "raiseToMicro": RI}),
        json!({"decision": "raise_once", "raiseToMicro": RI, "retypedRaiseToMicro": RI * 10}),
        json!({"decision": "raise_once", "raiseToMicro": RI * 10, "retypedRaiseToMicro": RI}),
    ];
    for body in bodies {
        let r = resolve(&rig, &s, &ask.id, &body.to_string()).await;
        refused_in_words(&r);
        assert!(r.body.contains("typed"), "{}", r.text());
        assert!(
            confirm_frame(&mut ws, QUIET).await.is_none(),
            "no token for {body}"
        );
        assert_eq!(item(&rig, &ask.id).status, "open");
        assert!(raises(&rig).is_empty());
        assert_eq!(audit_without_refusals(&rig), before, "nothing written");
    }

    // Typed twice and equal: the exchange goes through as story 4.3 built.
    let (_issued, token) = issue(&rig, &s, &mut ws, &ask.id, RI).await;
    let r = resolve(&rig, &s, &ask.id, &raise_body_with(RI, &token.token)).await;
    assert_eq!(r.status, 200, "{}", r.text());
    assert_eq!(raises(&rig).len(), 1);
}

/// The second call carries the retyped amount too: a token with a body
/// whose retype differs is refused (the token is spent) and nothing is
/// written.
#[tokio::test]
async fn step_two_with_a_different_retype_is_refused_and_writes_nothing() {
    let rig = with_project_writer().await;
    let (_run, ask) = budget_ask_on(&rig, "wf").await;
    let s = rig.sign_in().await;
    let mut ws = rig.events_with_session(&s, None).await;
    let (_issued, token) = issue(&rig, &s, &mut ws, &ask.id, RI).await;
    let before = audit_without_refusals(&rig);

    let body = json!({
        "decision": "raise_once",
        "raiseToMicro": RI,
        "retypedRaiseToMicro": RI + 1,
        "confirmToken": token.token,
    });
    let r = resolve(&rig, &s, &ask.id, &body.to_string()).await;
    refused_in_words(&r);
    assert_eq!(item(&rig, &ask.id).status, "open");
    assert!(raises(&rig).is_empty());
    assert_eq!(audit_without_refusals(&rig), before, "nothing written");
}

/// A retyped amount belongs to Raise once only.
#[tokio::test]
async fn leave_stopped_takes_no_retyped_amount() {
    let rig = with_project_writer().await;
    let (_run, ask) = budget_ask_on(&rig, "wf").await;
    let s = rig.sign_in().await;
    let body = json!({"decision": "leave_stopped", "retypedRaiseToMicro": RI});
    let r = resolve(&rig, &s, &ask.id, &body.to_string()).await;
    refused_in_words(&r);
    assert_eq!(item(&rig, &ask.id).status, "open");
}
