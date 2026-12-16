//! Trust test, story 4.33b (AD-15, AD-16, AD-28; RULE-11's two-call
//! exchange): every Proposal counts as privilege-widening until story 4.17,
//! so its apply (and its Undo) needs story 4.3's confirm token, single use,
//! two minutes, the asking session's live socket, this exact request.
//!
//! Without a token the call writes nothing (202, the token on the asking
//! socket only); with no live socket 409 `websocket-required`; a replayed
//! or expired token, another Proposal's, another session's, one whose
//! socket closed, or an Undo token presented for an apply: 403
//! `confirm-token-invalid`; nothing is written in any case.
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

use std::time::Duration;

use apply::*;
use confirm::confirm_frame;
use serde_json::json;
use server::{envelope, secs};

const QUIET: Duration = Duration::from_millis(300);

#[tokio::test]
async fn no_token_writes_nothing_and_no_socket_is_websocket_required() {
    let a = applying().await;
    let rig = &a.rig;
    let made = proposed(&a).await;
    let s = rig.sign_in().await;
    let was = written(&a);
    let r = inbox::resolve(rig, &s, &made.item_id, APPLY).await;
    envelope(&r, 409, "websocket-required");
    assert_eq!(written(&a), was);

    let other = rig.sign_in().await;
    let mut other_ws = rig.events_with_session(&other, None).await;
    let mut ws = rig.events_with_session(&s, None).await;
    let (issued, _) = issue_apply(rig, &s, &mut ws, &made.item_id).await;
    assert!(issued["requestId"].is_string(), "{issued}");
    assert!(
        confirm_frame(&mut other_ws, QUIET).await.is_none(),
        "the token goes to the asking session only"
    );
    // An empty token is no confirmation.
    let r = inbox::resolve(rig, &s, &made.item_id, &apply_with("")).await;
    assert!((400..500).contains(&r.status), "{}", r.text());
    assert_eq!(written(&a), was, "nothing written");
}

#[tokio::test]
async fn replayed_expired_and_foreign_tokens_are_refused_and_nothing_is_written() {
    let a = applying().await;
    let rig = &a.rig;
    let made = proposed(&a).await;
    let other_made = proposed_with(&a, seat_patch(json!(3)), false).await;
    let s = rig.sign_in().await;
    let thief = rig.sign_in().await;
    let _thief_ws = rig.events_with_session(&thief, None).await;
    let mut ws = rig.events_with_session(&s, None).await;
    let was = written(&a);

    // Another session presents it.
    let (_, token) = issue_apply(rig, &s, &mut ws, &made.item_id).await;
    let r = inbox::resolve(rig, &thief, &made.item_id, &apply_with(&token)).await;
    envelope(&r, 403, "confirm-token-invalid");
    // ... and then it is used up.
    let r = inbox::resolve(rig, &s, &made.item_id, &apply_with(&token)).await;
    envelope(&r, 403, "confirm-token-invalid");

    // Expired.
    let (_, token) = issue_apply(rig, &s, &mut ws, &made.item_id).await;
    rig.clock.advance(secs(121));
    let r = inbox::resolve(rig, &s, &made.item_id, &apply_with(&token)).await;
    envelope(&r, 403, "confirm-token-invalid");
    rig.clock.set(server::T0);

    // Another Proposal's token.
    let (_, token) = issue_apply(rig, &s, &mut ws, &other_made.item_id).await;
    let r = inbox::resolve(rig, &s, &made.item_id, &apply_with(&token)).await;
    envelope(&r, 403, "confirm-token-invalid");

    // An Undo's token is not an apply's (nothing is applied yet: Undo's
    // call 1 is refused, so the token comes from an apply of the other).
    let (_, token) = issue_apply(rig, &s, &mut ws, &made.item_id).await;
    let r = post(rig, &s, &undo_path(&made.item_id), &undo_with(&token)).await;
    assert!((400..500).contains(&r.status), "{}", r.text());
    let r = inbox::resolve(rig, &s, &made.item_id, &apply_with(&token)).await;
    envelope(&r, 403, "confirm-token-invalid");

    // Its socket closed.
    let (_, token) = issue_apply(rig, &s, &mut ws, &made.item_id).await;
    ws.close().await;
    tokio::time::sleep(Duration::from_millis(200)).await;
    let _again = rig.events_with_session(&s, None).await;
    let r = inbox::resolve(rig, &s, &made.item_id, &apply_with(&token)).await;
    envelope(&r, 403, "confirm-token-invalid");

    assert_eq!(written(&a), was, "nothing written");
    let reader = a.store().reader().unwrap();
    assert!(reader.proposal_application(&made.id).unwrap().is_none());
    let log = serde_json::to_string(&support::audit(&reader)).unwrap();
    assert!(!log.contains(&token), "no token audited");
}

#[tokio::test]
async fn undo_takes_its_own_token_too() {
    let a = applying().await;
    let rig = &a.rig;
    let made = proposed(&a).await;
    let s = rig.sign_in().await;
    let mut ws = rig.events_with_session(&s, None).await;
    let _ = apply(rig, &s, &mut ws, &made.item_id).await;
    let was = written(&a);
    let path = undo_path(&made.item_id);

    // An apply-shaped token is not an Undo's: none is held for this item
    // now, so a made-up one is refused.
    let r = post(rig, &s, &path, &undo_with(&"b".repeat(64))).await;
    envelope(&r, 403, "confirm-token-invalid");
    let (_, token) = first_call(rig, &s, &mut ws, &path, "{}").await;
    rig.clock.advance(secs(121));
    let r = post(rig, &s, &path, &undo_with(&token)).await;
    envelope(&r, 403, "confirm-token-invalid");
    rig.clock.set(server::T0);
    assert_eq!(written(&a), was, "nothing undone");
}
