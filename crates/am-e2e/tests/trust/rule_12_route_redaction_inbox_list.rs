//! RULE-12 trust test (epic 3 story 27; AD-17): `GET /api/v1/inbox`
//! returns each open item's title and body; a registered canary planted in
//! both is absent from the response, and the request changes no table's
//! row count. No network beyond 127.0.0.1.
#![forbid(unsafe_code)]

#[path = "support/server.rs"]
mod server;

#[path = "support/inbox.rs"]
mod inbox;

#[path = "support/route_redaction.rs"]
mod route_redaction;

use inbox::{INBOX, with_project_writer};
use route_redaction::{assert_redacted, counts, db, plant, register};
use server::TOKEN_HEADER;

#[tokio::test]
async fn the_inbox_list_redacts_titles_and_bodies() {
    register();
    let rig = with_project_writer().await;
    let planted = plant(&rig);
    let db = db(&rig);
    let before = counts(&db);

    let r = rig.get(INBOX, &[(TOKEN_HEADER, rig.token())]).await;

    assert_redacted("the open items", &r);
    let v: serde_json::Value = serde_json::from_str(&r.body).unwrap();
    assert_eq!(v[0]["id"], planted.item.as_str(), "{}", r.body);
    assert!(
        v[0]["title"]
            .as_str()
            .is_some_and(|t| t.starts_with("Review ")),
        "{}",
        r.body
    );
    assert_eq!(counts(&db), before, "the read changed no table");
}
