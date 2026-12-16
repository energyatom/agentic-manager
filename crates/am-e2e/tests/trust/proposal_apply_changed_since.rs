//! Trust test, story 4.33b (AD-16; owner, 2026-12-15): a Proposal is
//! applied only on the config it was made from.
//!
//! - The touched file edited through the app after the Proposal's snapshot
//!   (its run's start): 409 `proposal-changed-since`, `reproposeOffered:
//!   true`, nothing written; a re-proposal pins the config now and then
//!   applies.
//! - The touched file has no History and the project's snapshot is not the
//!   Proposal's: refused the same way (fail closed).
//! - The file changed on disk outside the app, not yet reloaded: 409
//!   `config-changed` with the Reload words, nothing written.
//!
//! FakeLlm only; written before the code.
#![forbid(unsafe_code)]

#[path = "../../../am-app/tests/support/widening.rs"]
mod widening_confirm;
use widening_confirm::ConfirmAll as _;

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

use am_config::{ConfigEdit, EditOp};
use am_domain::Actor;
use apply::*;
use serde_json::json;
use server::envelope;

fn owner() -> Actor {
    Actor::Human {
        person: "owner".into(),
        hat: "Owner".into(),
    }
}

fn per_week(v: i64) -> ConfigEdit {
    ConfigEdit {
        file: SEAT.into(),
        ops: vec![EditOp::Set {
            path: vec!["budget".into(), "per_week".into()],
            value: json!(v),
        }],
        body: None,
    }
}

#[tokio::test]
async fn an_app_edit_since_the_snapshot_is_refused_with_the_repropose_offer() {
    let a = applying().await;
    let rig = &a.rig;
    let made = proposed(&a).await;
    a.writer().apply_any(owner(), per_week(11)).unwrap();
    let s = rig.sign_in().await;
    let _ws = rig.events_with_session(&s, None).await;
    let was = written(&a);

    let r = inbox::resolve(rig, &s, &made.item_id, APPLY).await;
    let e = envelope(&r, 409, "proposal-changed-since");
    assert!(e.message.contains("changed"), "{}", e.message);
    assert_eq!(details(&r)["reproposeOffered"], true, "{}", r.body);
    assert_eq!(written(&a), was, "nothing written");

    // The offer: re-propose pins the config now, and that one applies.
    let r = post(
        rig,
        &s,
        &format!("/api/v1/inbox/{}/repropose", made.item_id),
        "{}",
    )
    .await;
    assert_eq!(r.status, 200, "{}", r.text());
    let again: serde_json::Value = serde_json::from_str(&r.body).unwrap();
    let item = again["itemId"].as_str().unwrap().to_string();
    let mut ws = rig.events_with_session(&s, None).await;
    let applied = apply(rig, &s, &mut ws, &item).await;
    assert!(applied["historyId"].is_string(), "{applied}");
    let text = String::from_utf8_lossy(&a.seat()).into_owned();
    assert!(
        text.contains("per_run: 2") && text.contains("per_week: 11"),
        "{text}"
    );
}

#[tokio::test]
async fn no_history_and_another_snapshot_is_refused_too() {
    let a = applying().await;
    let rig = &a.rig;
    let made = proposed(&a).await;
    a.set_snapshot(Ok(inbox::OTHER.to_string()));
    let s = rig.sign_in().await;
    let _ws = rig.events_with_session(&s, None).await;
    let was = written(&a);
    let r = inbox::resolve(rig, &s, &made.item_id, APPLY).await;
    envelope(&r, 409, "proposal-changed-since");
    assert_eq!(details(&r)["reproposeOffered"], true, "{}", r.body);
    assert_eq!(written(&a), was);
}

#[tokio::test]
async fn an_outside_change_not_yet_reloaded_is_refused_with_the_reload_words() {
    let a = applying().await;
    let rig = &a.rig;
    // The app wrote the file once (History holds it) before the run.
    a.writer().apply_any(owner(), per_week(11)).unwrap();
    let made = proposed(&a).await;
    // Then it is changed on disk outside the app.
    let mut text = String::from_utf8(a.seat()).unwrap();
    text.push_str("An outside line.\n");
    std::fs::write(a.root.join(SEAT), text).unwrap();
    let s = rig.sign_in().await;
    let _ws = rig.events_with_session(&s, None).await;
    let was = written(&a);
    let r = inbox::resolve(rig, &s, &made.item_id, APPLY).await;
    let e = envelope(&r, 409, "config-changed");
    assert!(e.message.contains("outside the app"), "{}", e.message);
    assert!(e.message.contains("Reload"), "{}", e.message);
    assert_eq!(written(&a), was);
}
