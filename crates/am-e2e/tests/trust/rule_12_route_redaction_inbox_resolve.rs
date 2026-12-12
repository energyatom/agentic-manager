//! RULE-12 trust test (epic 3 story 27; AD-17): `POST
//! /api/v1/inbox/{id}/resolve` answers with the item (title, body) and its
//! run (workflow); a registered canary planted in them is absent from the
//! response. A resolve changes state by design, so the test shows that
//! nothing stored was rewritten instead of comparing row counts (plan R5):
//! the item's title and body and the draft's output still hold the canary.
//! No network beyond 127.0.0.1.
#![forbid(unsafe_code)]

#[path = "support/server.rs"]
mod server;

#[path = "support/inbox.rs"]
mod inbox;

#[path = "support/route_redaction.rs"]
mod route_redaction;

use inbox::{resolve, with_project_writer};
use route_redaction::{assert_redacted, body, output, plant, register, title, workflow};

#[tokio::test]
async fn a_resolve_answers_redacted_and_rewrites_nothing_stored() {
    register();
    let rig = with_project_writer().await;
    let planted = plant(&rig);
    let s = rig.sign_in().await;

    let r = resolve(&rig, &s, &planted.item, r#"{"decision":"reject"}"#).await;

    assert_redacted("the resolution", &r);
    let v: serde_json::Value = serde_json::from_str(&r.body).unwrap();
    assert_eq!(v["item"]["status"], "resolved", "{}", r.body);
    let reader = rig.store.as_ref().unwrap().reader().unwrap();
    let item = reader.inbox_item(&planted.item).unwrap().unwrap();
    assert_eq!(item.title, title(), "the stored title is unchanged");
    assert_eq!(item.body.words(), body(), "the stored body is unchanged");
    let draft = reader
        .steps(&planted.run)
        .unwrap()
        .into_iter()
        .find(|s| s.id == planted.draft)
        .unwrap();
    assert_eq!(
        draft.output,
        Some(output()),
        "the stored output is unchanged"
    );
    assert_eq!(
        reader.run(&planted.run).unwrap().unwrap().workflow,
        workflow(),
        "the stored workflow is unchanged"
    );
}
