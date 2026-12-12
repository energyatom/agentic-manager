//! Trust test, epic 4 story 4 (R6; AD-14, AD-15, AD-20 as amended
//! 2026-12-12; RULE-11): Stop everything over the API.
//!
//! - `POST /api/v1/stop` (CLI class: the CLI token with no Origin, or a
//!   session) sets the persisted flag as the person and pauses every
//!   active schedule with reason stop; the answer says what it stopped.
//! - `POST /api/v1/stop/release` clears it only for a person's browser
//!   session: the CLI token is refused in words, as a schedule resume is
//!   until story 9.6 (owner decision on PR 145, Q5), with nothing written
//!   and the flag still set. The release resumes no schedule and is
//!   audited as the person; with no stop held it is refused.
//!
//! On 3.2's server rig with the project's writer (no run driver). No
//! network beyond 127.0.0.1. Written before the routes exist (tester,
//! 2026-12-13).
#![forbid(unsafe_code)]

#[path = "support/server.rs"]
mod server;

#[path = "support/inbox.rs"]
mod inbox;

use am_domain::Actor;
use am_store::{Reader, WriteCommand};
use inbox::with_project_writer;
use server::{Resp, Rig, TOKEN_HEADER, any_envelope};

const STOP: &str = "/api/v1/stop";
const RELEASE: &str = "/api/v1/stop/release";

fn owner() -> Actor {
    Actor::Human {
        person: "owner".into(),
        hat: "Owner".into(),
    }
}

/// One active schedule; its id.
fn active_schedule(rig: &Rig) -> String {
    let id = am_store::new_id();
    let w = rig.store.as_ref().unwrap().writer();
    w.exec(
        Actor::System {
            component: "scheduler".into(),
        },
        WriteCommand::SyncTrigger {
            trigger_id: id.clone(),
            workflow: "wf".into(),
            index: 0,
            cron: "0 8 * * 2".into(),
            tz: "UTC".into(),
            catch_up: "once".into(),
            next_fire: Some("2026-11-24T08:00:00Z".into()),
        },
    )
    .unwrap();
    w.exec(
        owner(),
        WriteCommand::ResumeTrigger {
            trigger_id: id.clone(),
            next_fire: "2026-11-24T08:00:00Z".into(),
        },
    )
    .unwrap();
    id
}

fn reader(rig: &Rig) -> Reader {
    rig.store.as_ref().unwrap().reader().unwrap()
}

fn actions(rig: &Rig, action: &str) -> Vec<serde_json::Value> {
    let mut out = Vec::new();
    reader(rig).export_audit_jsonl(&mut out).unwrap();
    String::from_utf8(out)
        .unwrap()
        .lines()
        .map(|l| serde_json::from_str::<serde_json::Value>(l).unwrap())
        .filter(|e| e["action"] == action)
        .collect()
}

async fn by_token(rig: &Rig, path: &str) -> Resp {
    rig.send("POST", path, &[(TOKEN_HEADER, rig.token())], "{}")
        .await
}

#[tokio::test]
async fn the_cli_token_stops_everything_and_only_a_session_releases_it() {
    let rig = with_project_writer().await;
    let id = active_schedule(&rig);

    let r = by_token(&rig, STOP).await;
    assert_eq!(r.status, 200, "{}", r.text());
    assert!(
        r.body.contains("paused 1 schedule"),
        "says what it stopped: {}",
        r.body
    );
    let flag = reader(&rig)
        .global_stop()
        .unwrap()
        .expect("the flag is set");
    assert!(flag.set_by.contains("human"), "{}", flag.set_by);
    assert_eq!(
        reader(&rig).trigger(&id).unwrap().unwrap().state,
        "paused:stop"
    );
    let set = actions(&rig, "stop.set");
    assert_eq!(set.len(), 1);
    assert_eq!(set[0]["actor"]["kind"], "human", "{}", set[0]);

    // The CLI token never releases (as a schedule resume, until 9.6).
    let r = by_token(&rig, RELEASE).await;
    assert!((400..500).contains(&r.status), "{}", r.text());
    any_envelope(&r, r.status);
    assert!(r.body.contains("agentic stop --release"), "{}", r.body);
    assert!(reader(&rig).global_stop().unwrap().is_some(), "still set");
    assert!(actions(&rig, "stop.released").is_empty(), "nothing written");

    // A GET changes nothing.
    let r = rig
        .send("GET", RELEASE, &[(TOKEN_HEADER, rig.token())], "")
        .await;
    assert!(r.status >= 400, "{}", r.text());
    assert!(reader(&rig).global_stop().unwrap().is_some());

    // A person's session releases it; no schedule is resumed.
    let s = rig.sign_in().await;
    let mut h = s.auth();
    h.push(("Origin", rig.origin()));
    let r = rig.send("POST", RELEASE, &h, "{}").await;
    assert_eq!(r.status, 200, "{}", r.text());
    assert!(reader(&rig).global_stop().unwrap().is_none(), "released");
    assert_eq!(
        reader(&rig).trigger(&id).unwrap().unwrap().state,
        "paused:stop",
        "the release resumes no schedule"
    );
    let released = actions(&rig, "stop.released");
    assert_eq!(released.len(), 1);
    assert_eq!(released[0]["actor"]["kind"], "human", "{}", released[0]);

    // Nothing holds now: a second release is refused, nothing written.
    let r = rig.send("POST", RELEASE, &h, "{}").await;
    assert!((400..500).contains(&r.status), "{}", r.text());
    assert_eq!(actions(&rig, "stop.released").len(), 1);
}
