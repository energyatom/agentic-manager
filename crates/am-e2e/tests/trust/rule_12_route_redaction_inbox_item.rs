//! RULE-12 trust test (epic 3 story 27; AD-17; owner, 2026-12-03, verbatim:
//! "redact GET /api/v1/inbox/{id}, and audit every route that returns
//! stored text, with a canary-key test per route."): `GET
//! /api/v1/inbox/{id}` returns the item's title and body, the raw step
//! output it carries and, once resolved, its note; a registered canary
//! planted in each is absent from the response, and the request changes no
//! table's row count. FakeLlm only; no network beyond 127.0.0.1.
#![forbid(unsafe_code)]

#[path = "support/server.rs"]
mod server;

#[path = "support/inbox.rs"]
mod inbox;

#[path = "support/route_redaction.rs"]
mod route_redaction;

use am_domain::{Decision, HumanActor, REVIEWER_HAT};
use inbox::{item_path, with_project_writer};
use route_redaction::{CANARY, assert_redacted, counts, db, plant, register};
use server::TOKEN_HEADER;

#[tokio::test]
async fn the_item_route_redacts_the_raw_output_and_the_note() {
    register();
    let rig = with_project_writer().await;
    let planted = plant(&rig);
    let db = db(&rig);

    // Open: the payload (the draft's raw output), title and body.
    let before = counts(&db);
    let r = rig
        .get(&item_path(&planted.item), &[(TOKEN_HEADER, rig.token())])
        .await;
    assert_redacted("the open item", &r);
    let v: serde_json::Value = serde_json::from_str(&r.body).unwrap();
    assert!(
        v["payload"]
            .as_str()
            .is_some_and(|p| p.contains("the draft says")),
        "the payload is returned, redacted: {}",
        r.body
    );
    assert_eq!(counts(&db), before, "the read changed no table");

    // Resolved with a return whose note holds the canary.
    rig.store
        .as_ref()
        .unwrap()
        .writer()
        .resolve_inbox_item(
            HumanActor::new("owner", REVIEWER_HAT),
            &planted.item,
            Decision::Return,
            Some(format!("tighten it; the key {CANARY} leaked")),
        )
        .unwrap();
    let before = counts(&db);
    let s = rig.sign_in().await;
    for h in [vec![(TOKEN_HEADER, rig.token())], s.auth()] {
        let r = rig.get(&item_path(&planted.item), &h).await;
        assert_redacted("the resolved item", &r);
        let v: serde_json::Value = serde_json::from_str(&r.body).unwrap();
        assert!(
            v["note"].as_str().is_some_and(|n| n.contains("tighten it")),
            "the note is returned, redacted: {}",
            r.body
        );
    }
    assert_eq!(counts(&db), before, "the reads changed no table");
}
