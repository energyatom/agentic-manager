//! RULE-12 trust test (epic 3 story 27; AD-17; owner, 2026-12-03, DR-270):
//! `GET /api/v1/lineage/{kind}/{id}` returns step keys and labels; a
//! registered canary planted in the step keys is absent from the response
//! for the run and for the Inbox item, and the request changes no table's
//! row count. Story 3.17 built this route redacted, so this test is green
//! before 3.27's build; it keeps the route in the per-route set. No network
//! beyond 127.0.0.1.
#![forbid(unsafe_code)]

#[path = "support/server.rs"]
mod server;

#[path = "support/inbox.rs"]
mod inbox;

#[path = "support/route_redaction.rs"]
mod route_redaction;

use inbox::with_project_writer;
use route_redaction::{assert_redacted, counts, db, plant, register};
use server::TOKEN_HEADER;

#[tokio::test]
async fn the_lineage_route_redacts_the_step_keys() {
    register();
    let rig = with_project_writer().await;
    let planted = plant(&rig);
    let db = db(&rig);
    let before = counts(&db);

    for path in [
        format!("/api/v1/lineage/run/{}", planted.run),
        format!("/api/v1/lineage/inbox-item/{}", planted.item),
    ] {
        let r = rig.get(&path, &[(TOKEN_HEADER, rig.token())]).await;
        assert_redacted(&path, &r);
    }
    assert_eq!(counts(&db), before, "the reads changed no table");
}
