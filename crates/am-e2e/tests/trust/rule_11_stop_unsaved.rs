//! Trust test, epic connectors-sources story 32 (DR-586, DR-589; AD-20;
//! RULE-11): Stop all in the app when its flag cannot be written.
//!
//! - The answer says that everything is stopped now, that the stop could not
//!   be saved, that it will not hold after a restart, and that only a restart
//!   ends it; `GET /api/v1/stop` says that it holds.
//! - The app's release cannot end it, alone (refused) or together with a stop
//!   that was saved (that one is released, and the words say what still
//!   holds).
//! - A stop that was saved, and its release, say nothing of it.
//!
//! On 3.2's server rig with the project's writer (no run driver). No network
//! beyond 127.0.0.1.
#![forbid(unsafe_code)]

#[path = "support/server.rs"]
mod server;

#[path = "support/inbox.rs"]
mod inbox;

use inbox::with_project_writer;
use serde_json::Value;
use server::{Resp, Rig, Session, TOKEN_HEADER, any_envelope};

const STOP: &str = "/api/v1/stop";
const RELEASE: &str = "/api/v1/stop/release";

fn sql(rig: &Rig, text: &str) {
    let db = rusqlite::Connection::open(rig.runtime.as_ref().unwrap().state_db()).unwrap();
    db.execute_batch(text).unwrap();
}

/// From here on the flag of a Stop everything cannot be written.
fn break_the_flag(rig: &Rig) {
    sql(
        rig,
        "CREATE TRIGGER no_stop BEFORE INSERT ON global_stop
         BEGIN SELECT RAISE(ABORT, 'test fault: this commit fails'); END;",
    );
}

fn is_saved(rig: &Rig) -> bool {
    let reader = rig.store.as_ref().unwrap().reader().unwrap();
    reader.global_stop().unwrap().is_some()
}

fn json(r: &Resp) -> Value {
    serde_json::from_str(&r.body).unwrap()
}

async fn post(rig: &Rig, s: &Session, path: &str) -> Resp {
    let mut h = s.auth();
    h.push(("Origin", rig.origin()));
    rig.send("POST", path, &h, "{}").await
}

/// `held` and `heldUntilRestart` as the app reads them.
async fn holds(rig: &Rig) -> (Value, Value) {
    let r = rig.get(STOP, &[(TOKEN_HEADER, rig.token())]).await;
    assert_eq!(r.status, 200, "{}", r.text());
    let state = json(&r);
    (state["held"].clone(), state["heldUntilRestart"].clone())
}

#[tokio::test]
async fn a_stop_that_could_not_be_saved_says_so_and_no_release_ends_it() {
    let rig = with_project_writer().await;
    let s = rig.sign_in().await;
    break_the_flag(&rig);

    let r = post(&rig, &s, STOP).await;
    assert_eq!(r.status, 500, "{}", r.text());
    any_envelope(&r, 500);
    let said = json(&r);
    assert_eq!(said["code"], "stop-not-persisted");
    let message = said["message"].as_str().unwrap();
    for words in [
        "in force now",
        "could not be saved",
        "will not hold after a restart",
    ] {
        assert!(message.contains(words), "`{words}` in: {message}");
    }
    let fix = said["fix"].as_str().unwrap();
    assert!(fix.contains("the app's release cannot"), "{fix}");
    assert!(!fix.contains("--release"), "{fix}");
    assert!(!is_saved(&rig));
    assert_eq!(holds(&rig).await, (false.into(), true.into()));

    // Alone it is nothing that a release can end.
    let r = post(&rig, &s, RELEASE).await;
    assert_eq!(r.status, 409, "{}", r.text());
    let message = json(&r)["message"].as_str().unwrap().to_string();
    assert!(message.contains("could not be saved"), "{message}");
    assert!(message.contains("restart"), "{message}");

    // Pressed again, once it can be saved: both hold.
    sql(&rig, "DROP TRIGGER no_stop");
    let r = post(&rig, &s, STOP).await;
    assert_eq!(r.status, 200, "{}", r.text());
    let words = json(&r)["words"].as_str().unwrap().to_string();
    assert!(words.contains("could not be saved"), "{words}");
    assert!(words.contains("restart"), "{words}");
    assert!(is_saved(&rig));
    assert_eq!(holds(&rig).await, (true.into(), true.into()));

    // The release ends the saved one, and does not say `released` alone.
    let r = post(&rig, &s, RELEASE).await;
    assert_eq!(r.status, 200, "{}", r.text());
    let done = json(&r);
    assert_eq!(done["held"], true, "{done}");
    let words = done["words"].as_str().unwrap();
    assert!(words.contains("still holds"), "{words}");
    assert!(words.contains("restart"), "{words}");
    assert!(!is_saved(&rig));
    assert_eq!(holds(&rig).await, (false.into(), true.into()));
    assert_eq!(post(&rig, &s, RELEASE).await.status, 409);
}

#[tokio::test]
async fn a_saved_stop_and_its_release_work_as_before() {
    let rig = with_project_writer().await;
    let s = rig.sign_in().await;
    assert_eq!(holds(&rig).await, (false.into(), false.into()));

    let r = post(&rig, &s, STOP).await;
    assert_eq!(r.status, 200, "{}", r.text());
    assert!(!r.body.contains("could not be saved"), "{}", r.body);
    assert_eq!(holds(&rig).await, (true.into(), false.into()));

    let r = post(&rig, &s, RELEASE).await;
    assert_eq!(r.status, 200, "{}", r.text());
    assert_eq!(json(&r)["held"], false);
    assert!(!r.body.contains("still holds"), "{}", r.body);
    assert_eq!(holds(&rig).await, (false.into(), false.into()));
}
