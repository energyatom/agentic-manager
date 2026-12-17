//! Trust test, story 4.18c (R18; AD-15, AD-16; owner, 2026-12-17: PR 211
//! Q1, PR 217 Q1): `cleanup: delete` is lifted behind the typed Source id.
//! A hand edit setting it after the owner's approval is held at startup
//! and at Reload, like every widening; the Reload's confirming call is
//! refused, its token used up and nothing written, unless it carries the
//! Source's id typed (`typedSourceIds`); with it, the change is taken in.
//!
//! FakeLlm only. Written before the change.
#![forbid(unsafe_code)]
#![cfg(unix)]

#[path = "../engine/support/mod.rs"]
mod support;

#[path = "support/server.rs"]
mod server;

#[path = "support/grant.rs"]
mod grant;

use am_store::{GrantReason, Store};
use grant::*;
use serde_json::json;

const SENTENCE: &str = "Sets the Source drops to delete each dropped file permanently";

fn typed(token: &str, ids: &[&str]) -> String {
    json!({"confirmToken": token, "typedSourceIds": ids}).to_string()
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn cleanup_delete_is_confirmed_only_with_the_source_id_typed() {
    let cli = support::cli();
    let root = cli.copy_of("drop-folder");
    cli.open_once(&root);
    let db = cli.db(&root);
    approve(&Store::open(&db).unwrap(), &root, GrantReason::FirstLoad);
    hand_edit(
        root.as_path(),
        "sources/drops.yaml",
        "output:",
        "cleanup: delete\noutput:",
    );

    let s = served_on(cli, root).await;
    let hold = s.hold().await;
    assert!(hold.held, "{hold:?}");
    let session = s.rig.sign_in().await;
    let mut ws = s.rig.events_with_session(&session, None).await;

    let (issued, token) = s.call_one(&session, &mut ws).await;
    let shown = preview_sentences(&issued);
    assert!(any_holds(&shown, SENTENCE), "{shown:?}");
    assert!(
        issued.words.contains("type") && issued.words.contains("drops"),
        "call 1 asks for the Source id typed: {}",
        issued.words
    );

    // The token alone: refused, nothing written, the token used up.
    let r = s.reload(&session, &with_token(&token)).await;
    assert_eq!(r.status, 422, "{}", r.text());
    assert_eq!(code(&r), "typed-source-id-required", "{}", r.text());
    assert!(r.body.contains("drops"), "{}", r.body);
    assert_eq!(s.approved().unwrap().version, 1, "nothing written");
    let again = s.reload(&session, &typed(&token, &["drops"])).await;
    assert_eq!(again.status, 403, "the token is used up: {}", again.text());

    // Another id typed: refused the same way.
    let (_, token) = s.call_one(&session, &mut ws).await;
    let r = s.reload(&session, &typed(&token, &["other"])).await;
    assert_eq!(r.status, 422, "{}", r.text());
    assert_eq!(s.approved().unwrap().version, 1, "nothing written");

    // The id typed: taken in.
    let (_, token) = s.call_one(&session, &mut ws).await;
    let r = s.reload(&session, &typed(&token, &["drops"])).await;
    assert_eq!(r.status, 200, "{}", r.text());
    assert_eq!(s.approved().unwrap().version, 2);
    assert!(!s.hold().await.held);
}

/// The body stays strict: a misspelt field is refused before anything is
/// looked at.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn an_unknown_body_field_is_still_refused() {
    let cli = support::cli();
    let root = cli.copy_of("drop-folder");
    cli.open_once(&root);
    let db = cli.db(&root);
    approve(&Store::open(&db).unwrap(), &root, GrantReason::FirstLoad);
    hand_edit(
        root.as_path(),
        "sources/drops.yaml",
        "output:",
        "cleanup: delete\noutput:",
    );
    let s = served_on(cli, root).await;
    let session = s.rig.sign_in().await;
    let r = s
        .reload(&session, &json!({"typedSourceId": "drops"}).to_string())
        .await;
    assert_eq!(r.status, 400, "{}", r.text());
}
