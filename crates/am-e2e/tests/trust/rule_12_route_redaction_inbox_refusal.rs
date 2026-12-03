//! RULE-12 trust test (epic 3 story 27, review fixes; AD-17): a resolve
//! refusal whose words come from outside the server (`config-changed`
//! carries the pin check's reason) holds no registered canary, and the
//! refused request changes no table's row count. No network beyond
//! 127.0.0.1.
#![forbid(unsafe_code)]

#[path = "support/server.rs"]
mod server;

#[path = "support/inbox.rs"]
mod inbox;

#[path = "support/route_redaction.rs"]
mod route_redaction;

use inbox::{FakePin, PINNED, resolve, with_pin};
use route_redaction::{CANARY, counts, db, plant, register};
use server::envelope;

#[tokio::test]
async fn a_config_changed_refusal_redacts_its_words() {
    register();
    let pin = FakePin::new(PINNED);
    let rig = with_pin(Some(pin.clone())).await;
    let planted = plant(&rig);
    pin.set(Err(format!("the config names a key {CANARY}")));
    let db = db(&rig);
    let before = counts(&db);
    let s = rig.sign_in().await;

    let r = resolve(&rig, &s, &planted.item, r#"{"decision":"approve"}"#).await;

    envelope(&r, 409, "config-changed");
    assert!(
        !r.body.contains(CANARY) && !r.body.contains(&CANARY[..16]),
        "the canary is in the refusal: {}",
        r.body
    );
    assert!(
        r.body.contains(am_domain::redaction::MARKER),
        "the marker shows where it stood: {}",
        r.body
    );
    assert_eq!(counts(&db), before, "the refusal changed no table");
}
