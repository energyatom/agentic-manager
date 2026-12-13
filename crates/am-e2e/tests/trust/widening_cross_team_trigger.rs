//! Trust test, AD-15 / AD-16 / AD-44 (epic 4 story 15; ticket verify:
//! "adding a cross-department event trigger without the confirm token is
//! refused"; plan Q2): an event trigger whose source is another team's
//! workflow is resumed over `POST /api/v1/schedules/{id}/resume` only in
//! two steps, as Raise once is (story 4.3): the first call writes nothing
//! and sends a single-use confirm token over the asking session's live
//! WebSocket (202 `ConfirmIssuedDto`); the second carries it
//! (`{"confirmToken": T}`) and resumes. A wrong token is 403
//! `confirm-token-invalid` and writes nothing; the CLI token never
//! resumes. A same-team event trigger resumes in one call.
//!
//! On 3.2's server rig with the project's writer. Written before the
//! confirm step exists (tester, 2026-12-13).
#![forbid(unsafe_code)]

#[path = "support/server.rs"]
mod server;

#[path = "support/inbox.rs"]
mod inbox;

#[path = "../engine/support/mod.rs"]
mod support;

#[path = "support/budget.rs"]
mod budget;

#[path = "support/budget_run.rs"]
mod budget_run;

#[path = "support/confirm.rs"]
mod confirm;

use std::time::Duration;

use am_domain::Actor;
use am_store::WriteCommand;
use confirm::confirm_frame;
use inbox::with_project_writer;
use server::{Resp, Rig, Session, TOKEN_HEADER, envelope};

fn scheduler() -> Actor {
    Actor::System {
        component: "scheduler".into(),
    }
}

/// A synced event trigger of `workflow` (`paused:owner`).
fn event_trigger(rig: &Rig, workflow: &str, cross_team: bool) -> String {
    let id = am_store::new_id();
    rig.store
        .as_ref()
        .unwrap()
        .writer()
        .exec(
            scheduler(),
            WriteCommand::SyncEventTrigger {
                trigger_id: id.clone(),
                workflow: workflow.into(),
                index: 0,
                on: "workflow_completed:wf-source".into(),
                only_if: "succeeded".into(),
                cross_team,
                max_chain_depth: 3,
            },
        )
        .unwrap();
    id
}

fn state(rig: &Rig, id: &str) -> String {
    rig.store
        .as_ref()
        .unwrap()
        .reader()
        .unwrap()
        .trigger(id)
        .unwrap()
        .unwrap()
        .state
}

fn audit(rig: &Rig) -> Vec<serde_json::Value> {
    support::audit(&rig.store.as_ref().unwrap().reader().unwrap())
        .into_iter()
        .filter(|e| e["action"] != "api.refused")
        .collect()
}

async fn resume(rig: &Rig, s: &Session, id: &str, body: &str) -> Resp {
    let mut h = s.auth();
    h.push(("Origin", rig.origin()));
    rig.send("POST", &format!("/api/v1/schedules/{id}/resume"), &h, body)
        .await
}

#[tokio::test]
async fn a_cross_team_event_trigger_resumes_only_with_the_confirm_token_from_the_sessions_socket() {
    let rig = with_project_writer().await;
    let id = event_trigger(&rig, "wf", true);
    let s = rig.sign_in().await;
    let mut ws = rig.events_with_session(&s, None).await;
    let before = audit(&rig);

    // The CLI token never resumes.
    let r = rig
        .send(
            "POST",
            &format!("/api/v1/schedules/{id}/resume"),
            &[(TOKEN_HEADER, rig.token())],
            "{}",
        )
        .await;
    assert!((400..500).contains(&r.status), "{}", r.text());

    // Step 1: nothing written, a token on the socket.
    let r = resume(&rig, &s, &id, "{}").await;
    assert_eq!(r.status, 202, "{}", r.text());
    let issued: am_api::ConfirmIssuedDto = serde_json::from_str(&r.body).unwrap();
    assert!(!issued.words.trim().is_empty(), "{}", r.body);
    let frame = confirm_frame(&mut ws, Duration::from_secs(5))
        .await
        .expect("the confirm.token frame on the asking socket");
    let token: am_api::ConfirmTokenDto = serde_json::from_value(frame["data"].clone()).unwrap();
    assert_eq!(state(&rig, &id), "paused:owner");
    assert_eq!(audit(&rig), before, "step 1 writes nothing");

    // A wrong token: refused, nothing written.
    let bad = serde_json::json!({"confirmToken": "0".repeat(64)}).to_string();
    let r = resume(&rig, &s, &id, &bad).await;
    envelope(&r, 403, "confirm-token-invalid");
    assert_eq!(state(&rig, &id), "paused:owner");
    assert_eq!(audit(&rig), before, "nothing written");

    // The token of this trigger presented for another one: refused and
    // used up, so it no longer resumes its own either.
    let other = event_trigger(&rig, "wf-other", true);
    let before = audit(&rig);
    let good = serde_json::json!({"confirmToken": token.token}).to_string();
    let r = resume(&rig, &s, &other, &good).await;
    envelope(&r, 403, "confirm-token-invalid");
    let r = resume(&rig, &s, &id, &good).await;
    envelope(&r, 403, "confirm-token-invalid");
    assert_eq!(state(&rig, &id), "paused:owner");
    assert_eq!(state(&rig, &other), "paused:owner");
    assert_eq!(audit(&rig), before, "nothing written");

    // A fresh token resumes.
    let r = resume(&rig, &s, &id, "{}").await;
    assert_eq!(r.status, 202, "{}", r.text());
    let frame = confirm_frame(&mut ws, Duration::from_secs(5))
        .await
        .unwrap();
    let token: am_api::ConfirmTokenDto = serde_json::from_value(frame["data"].clone()).unwrap();
    let good = serde_json::json!({"confirmToken": token.token}).to_string();
    let r = resume(&rig, &s, &id, &good).await;
    assert_eq!(r.status, 200, "{}", r.text());
    assert_eq!(state(&rig, &id), "active");
    let last = audit(&rig).last().cloned().unwrap();
    assert_eq!(last["action"], "trigger.resumed", "{last}");
    assert_eq!(last["actor"]["kind"], "human", "{last}");
    assert_eq!(last["args"]["confirmed"], true, "{last}");
    // Paused again, the used token does not resume it a second time.
    rig.store
        .as_ref()
        .unwrap()
        .writer()
        .exec(
            Actor::Human {
                person: "owner".into(),
                hat: "Owner".into(),
            },
            WriteCommand::OwnerPauseTrigger {
                trigger_id: id.clone(),
            },
        )
        .unwrap();
    let r = resume(&rig, &s, &id, &good).await;
    envelope(&r, 403, "confirm-token-invalid");
    assert_eq!(state(&rig, &id), "paused:owner");

    // A token issued for one source does not confirm another: a sync that
    // changes the trigger's `on` between the two calls voids it.
    let r = resume(&rig, &s, &id, "{}").await;
    assert_eq!(r.status, 202, "{}", r.text());
    let frame = confirm_frame(&mut ws, Duration::from_secs(5))
        .await
        .unwrap();
    let token: am_api::ConfirmTokenDto = serde_json::from_value(frame["data"].clone()).unwrap();
    rig.store
        .as_ref()
        .unwrap()
        .writer()
        .exec(
            scheduler(),
            WriteCommand::SyncEventTrigger {
                trigger_id: id.clone(),
                workflow: "wf".into(),
                index: 0,
                on: "workflow_completed:wf-elsewhere".into(),
                only_if: "succeeded".into(),
                cross_team: true,
                max_chain_depth: 3,
            },
        )
        .unwrap();
    let good = serde_json::json!({"confirmToken": token.token}).to_string();
    let r = resume(&rig, &s, &id, &good).await;
    envelope(&r, 403, "confirm-token-invalid");
    assert_eq!(state(&rig, &id), "paused:owner");
}

#[tokio::test]
async fn a_cross_team_resume_without_a_session_socket_writes_nothing() {
    let rig = with_project_writer().await;
    let id = event_trigger(&rig, "wf", true);
    let s = rig.sign_in().await;
    let before = audit(&rig);
    let r = resume(&rig, &s, &id, "{}").await;
    assert!(
        (400..500).contains(&r.status),
        "no live socket, no token: {}",
        r.text()
    );
    assert_eq!(state(&rig, &id), "paused:owner");
    assert_eq!(audit(&rig), before, "nothing written");
}

#[tokio::test]
async fn a_same_team_event_trigger_resumes_in_one_call() {
    let rig = with_project_writer().await;
    let id = event_trigger(&rig, "wf", false);
    let s = rig.sign_in().await;
    let r = resume(&rig, &s, &id, "{}").await;
    assert_eq!(r.status, 200, "{}", r.text());
    assert_eq!(state(&rig, &id), "active");
}
