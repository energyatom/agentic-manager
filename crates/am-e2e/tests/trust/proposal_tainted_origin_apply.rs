//! Trust test, story 4.33b (AD-10 (b), AD-15; final review 2 security H2):
//! a tainted-origin Proposal is never approvable.
//!
//! - Its apply from a UI session is refused in words before any token is
//!   issued, and a valid token (taken for an ordinary Proposal of the same
//!   session and then presented) never lifts it: 409
//!   `proposal-tainted-origin`, nothing written.
//! - Its card shows the full text with Dismiss and "Start my own edit from
//!   this" only.
//! - "Start my own edit from this" returns the pre-filled patch as an
//!   unsaved edit (untrusted text, no Proposal id) with no file, History
//!   entry, item or audit entry changed.
//! - The store still counts zero approvable Proposals from a tainted step.
//!
//! FakeLlm only; written before the code.
#![forbid(unsafe_code)]

#[path = "../engine/support/mod.rs"]
mod support;

#[path = "support/server.rs"]
mod server;

#[path = "support/inbox.rs"]
mod inbox;

#[path = "support/confirm.rs"]
mod confirm;

#[path = "support/budget.rs"]
mod budget;

#[path = "support/budget_run.rs"]
mod budget_run;

#[path = "support/proposal.rs"]
mod proposal;

#[path = "support/apply.rs"]
mod apply;

use am_domain::proposal::ProposalClass;
use apply::*;
use serde_json::json;
use server::envelope;

#[tokio::test]
async fn a_tainted_origin_apply_is_refused_in_words_even_with_a_valid_token() {
    let a = applying().await;
    let rig = &a.rig;
    let bad = proposed_with(&a, seat_patch(json!(9)), true).await;
    assert_eq!(bad.class, ProposalClass::TaintedOrigin);
    proposal::assert_none_approvable(a.store());
    let s = rig.sign_in().await;
    let mut ws = rig.events_with_session(&s, None).await;
    let was = written(&a);

    // Call 1: refused before any token.
    let r = inbox::resolve(rig, &s, &bad.item_id, APPLY).await;
    let e = envelope(&r, 409, "proposal-tainted-origin");
    assert!(e.message.contains("untrusted"), "{}", e.message);
    assert!(e.message.contains("never"), "{}", e.message);
    assert!(
        confirm::confirm_frame(&mut ws, std::time::Duration::from_millis(300))
            .await
            .is_none(),
        "no token issued"
    );

    // A token this session holds (an ordinary Proposal's) never lifts it.
    let good = proposed(&a).await;
    let was = Written {
        items: written(&a).items,
        ..was
    };
    let (_, token) = issue_apply(rig, &s, &mut ws, &good.item_id).await;
    let r = inbox::resolve(rig, &s, &bad.item_id, &apply_with(&token)).await;
    envelope(&r, 409, "proposal-tainted-origin");
    // The token was burned with the refusal.
    let r = inbox::resolve(rig, &s, &good.item_id, &apply_with(&token)).await;
    envelope(&r, 403, "confirm-token-invalid");
    assert_eq!(written(&a), was, "nothing written");
    let reader = a.store().reader().unwrap();
    assert!(reader.proposal_application(&bad.id).unwrap().is_none());
}

#[tokio::test]
async fn its_card_offers_dismiss_and_my_own_edit_only_and_own_edit_writes_nothing() {
    let a = applying().await;
    let rig = &a.rig;
    let bad = proposed_with(&a, seat_patch(json!(9)), true).await;
    let s = rig.sign_in().await;
    let r = rig.get(&inbox::item_path(&bad.item_id), &s.auth()).await;
    assert_eq!(r.status, 200, "{}", r.text());
    let detail: serde_json::Value = serde_json::from_str(&r.body).unwrap();
    let mut actions: Vec<String> =
        serde_json::from_value(detail["proposal"]["actions"].clone()).unwrap();
    actions.sort();
    assert_eq!(actions, vec!["dismiss".to_string(), "own_edit".to_string()]);
    assert_eq!(detail["proposal"]["summary"]["untrusted"], true);

    let was = written(&a);
    let audit_before = support::audit(&a.store().reader().unwrap()).len();
    let r = post(rig, &s, &own_edit_path(&bad.item_id), "{}").await;
    assert_eq!(r.status, 200, "{}", r.text());
    let own: serde_json::Value = serde_json::from_str(&r.body).unwrap();
    assert_eq!(own["patches"]["untrusted"], true, "{own}");
    assert!(own["patches"]["text"].as_str().unwrap().contains("per_run"));
    assert_eq!(own["taintedOrigin"], true);
    assert!(!r.body.contains(&bad.id), "no Proposal id: {}", r.body);
    assert_eq!(written(&a), was, "no file, History or item changed");
    assert_eq!(
        support::audit(&a.store().reader().unwrap()).len(),
        audit_before,
        "no audit entry"
    );

    // An ordinary card offers apply, dismiss, re-propose and own edit.
    let good = proposed(&a).await;
    let r = rig.get(&inbox::item_path(&good.item_id), &s.auth()).await;
    let detail: serde_json::Value = serde_json::from_str(&r.body).unwrap();
    let mut actions: Vec<String> =
        serde_json::from_value(detail["proposal"]["actions"].clone()).unwrap();
    actions.sort();
    assert_eq!(actions, ["apply", "dismiss", "own_edit", "repropose"]);
}
