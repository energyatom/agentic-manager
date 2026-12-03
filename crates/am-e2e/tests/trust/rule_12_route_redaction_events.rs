//! RULE-12 trust test (epic 3 story 27; AD-17; plan R1): the event stream
//! at `GET /api/v1/events` publishes `run.updated` (the run's workflow) and
//! `step.updated` (the step's key); a registered canary planted in them is
//! absent from every frame for the planted run, and reading the stream
//! changes no table's row count. No network beyond 127.0.0.1.
#![forbid(unsafe_code)]

#[path = "support/server.rs"]
mod server;

#[path = "support/inbox.rs"]
mod inbox;

#[path = "support/route_redaction.rs"]
mod route_redaction;

use std::time::Duration;

use inbox::with_project_writer;
use route_redaction::{CANARY, counts, db, plant, register};

#[tokio::test]
async fn the_event_stream_redacts_the_workflow_and_step_keys() {
    register();
    let rig = with_project_writer().await;
    let _watch = am_server::watch_runs(&rig.state, Duration::from_millis(50));
    let s = rig.sign_in().await;
    let mut ws = rig.events_with_session(&s, Some(0)).await;
    // Let the watcher take its first look, then plant the run.
    tokio::time::sleep(Duration::from_millis(300)).await;
    let planted = plant(&rig);
    let db = db(&rig);
    let before = counts(&db);

    let (mut run_seen, mut step_seen) = (false, false);
    let mut frames = Vec::new();
    let deadline = tokio::time::Instant::now() + Duration::from_secs(10);
    while !(run_seen && step_seen) {
        let left = deadline.saturating_duration_since(tokio::time::Instant::now());
        let Some(e) = ws.next_event(left).await else {
            panic!("no run.updated and step.updated for the planted run; seen: {frames:#?}");
        };
        let text = serde_json::to_string(&e).unwrap();
        if e.kind == "run.updated" && e.data["id"] == planted.run.as_str() {
            run_seen = true;
            assert!(
                e.data["workflow"]
                    .as_str()
                    .is_some_and(|w| w.contains(am_domain::redaction::MARKER)),
                "{text}"
            );
        }
        if e.kind == "step.updated" && e.data["runId"] == planted.run.as_str() {
            step_seen = true;
        }
        frames.push(text);
    }
    for f in &frames {
        assert!(
            !f.contains(CANARY) && !f.contains(&CANARY[..16]),
            "a frame holds the canary: {f}"
        );
    }
    ws.close().await;
    assert_eq!(counts(&db), before, "reading the stream changed no table");
}
