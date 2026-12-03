//! RULE-12 trust test (epic 3 story 27; AD-17): `GET /api/v1/runs/{id}`,
//! the run detail, returns the run's workflow and each step's key; a
//! registered canary planted in them is absent from the response, and the
//! request changes no table's row count. No network beyond 127.0.0.1.
#![forbid(unsafe_code)]

#[path = "support/server.rs"]
mod server;

#[path = "support/inbox.rs"]
mod inbox;

#[path = "support/route_redaction.rs"]
mod route_redaction;

use inbox::with_project_writer;
use route_redaction::{assert_redacted, counts, db, plant, register};
use server::{RUNS, TOKEN_HEADER};

#[tokio::test]
async fn the_run_detail_redacts_the_workflow_and_step_keys() {
    register();
    let rig = with_project_writer().await;
    let planted = plant(&rig);
    let db = db(&rig);
    let before = counts(&db);

    let r = rig
        .get(
            &format!("{RUNS}/{}", planted.run),
            &[(TOKEN_HEADER, rig.token())],
        )
        .await;

    assert_redacted("the run detail", &r);
    let v: serde_json::Value = serde_json::from_str(&r.body).unwrap();
    assert_eq!(v["run"]["id"], planted.run.as_str(), "{}", r.body);
    assert_eq!(v["steps"].as_array().map(Vec::len), Some(3), "{}", r.body);
    assert!(
        v["steps"][0]["stepKey"]
            .as_str()
            .is_some_and(|k| k.starts_with("draft-")),
        "{}",
        r.body
    );
    assert_eq!(counts(&db), before, "the read changed no table");
}
