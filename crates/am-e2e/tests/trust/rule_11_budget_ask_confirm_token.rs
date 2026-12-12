//! Trust test, RULE-11 / RULE-15 (epic 4 story 3; AD-13, AD-14, AD-15,
//! AD-28; plan matrix rows "Leave stopped (API)", "Raise once, step 1",
//! "Raise once, step 2", "Token refusals"): a Budget ask is answered over
//! the UI-class resolve route only. Raise once is a two-call exchange: the
//! first call makes the server send a single-use confirm token over the
//! asking session's live WebSocket only; the second call carries it. Every
//! token mismatch is 403 `confirm-token-invalid`, writes nothing and
//! consumes the token; the CLI token is the guard's `ui-class-only`; no
//! live socket is 409 `websocket-required`. The token never reaches the
//! shared event replay.
//!
//! On 3.2's server rig with the project's writer (`support/inbox.rs`);
//! API pinned in `support/confirm.rs` and `support/budget_ask.rs`. FakeLlm
//! and FakeClock only; no network beyond 127.0.0.1. Written before the API
//! exists (tester, 2026-12-12).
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

use am_domain::Decision;
use confirm::*;
use inbox::{resolve, resolve_path, with_project_writer};
use server::{Rig, TOKEN_HEADER, envelope, secs};

const QUIET: Duration = Duration::from_millis(400);

fn raises(rig: &Rig) -> Vec<am_store::BudgetRaiseRow> {
    rig.store
        .as_ref()
        .unwrap()
        .reader()
        .unwrap()
        .budget_raises()
        .unwrap()
}

fn item(rig: &Rig, id: &str) -> am_store::InboxItemRow {
    rig.store
        .as_ref()
        .unwrap()
        .reader()
        .unwrap()
        .inbox_item(id)
        .unwrap()
        .unwrap()
}

fn audit(rig: &Rig) -> Vec<serde_json::Value> {
    support::audit(&rig.store.as_ref().unwrap().reader().unwrap())
}

/// Nothing about the ask changed: open, no raise, the audit unchanged
/// apart from `api.refused` entries.
fn unchanged(rig: &Rig, id: &str, before: &[serde_json::Value]) {
    assert_eq!(item(rig, id).status, "open");
    assert!(raises(rig).is_empty());
    let after: Vec<_> = audit(rig)
        .into_iter()
        .filter(|e| e["action"] != "api.refused")
        .collect();
    let before: Vec<_> = before
        .iter()
        .filter(|e| e["action"] != "api.refused")
        .cloned()
        .collect();
    assert_eq!(after, before, "nothing written");
}

/// Matrix row "Leave stopped (API)": 200, the item resolved
/// `leave_stopped`, the step still waiting; the CLI token is refused.
#[tokio::test]
async fn leave_stopped_over_the_ui_route_and_never_with_the_cli_token() {
    let rig = with_project_writer().await;
    let (run, ask) = budget_ask_on(&rig, "wf").await;
    let s = rig.sign_in().await;

    let r = rig
        .send(
            "POST",
            &resolve_path(&ask.id),
            &[(TOKEN_HEADER, rig.token())],
            LEAVE,
        )
        .await;
    envelope(&r, 403, "ui-class-only");
    assert_eq!(item(&rig, &ask.id).status, "open");

    let r = resolve(&rig, &s, &ask.id, LEAVE).await;
    assert_eq!(r.status, 200, "{}", r.text());
    let it = item(&rig, &ask.id);
    assert_eq!(it.decision, Some(Decision::LeaveStopped));
    let steps = rig
        .store
        .as_ref()
        .unwrap()
        .reader()
        .unwrap()
        .steps(&run)
        .unwrap();
    assert_eq!(steps[0].status, "waiting_human");
}

/// Matrix rows "Raise once, step 1 / step 2": 202 with a request id and
/// its expiry, one private frame on the asking session's socket (no other
/// session's), nothing written; then the same body with the token: 200,
/// the item resolved `raise_once`, one raise row, the step `running`,
/// `budget.raised` and `inbox.resolved` audited as a person. The token is
/// never in the shared replay nor the audit log.
#[tokio::test]
async fn raise_once_is_a_two_call_exchange_through_the_asking_sockets_token() {
    let rig = with_project_writer().await;
    let (run, ask) = budget_ask_on(&rig, "wf").await;
    let s = rig.sign_in().await;
    let other = rig.sign_in().await;
    let mut ws = rig.events_with_session(&s, None).await;
    let mut other_ws = rig.events_with_session(&other, None).await;
    let before = audit(&rig);

    let (issued, token) = issue(&rig, &s, &mut ws, &ask.id, RI).await;

    assert_eq!(token.request_id, issued.request_id);
    assert_eq!(token.item_id, ask.id);
    assert_eq!(token.expires_at, issued.expires_at);
    // Owner answer Q3: the confirm step says how far the raise reaches (a
    // run cap: this run only).
    assert!(issued.words.contains("this run only"), "{}", issued.words);
    assert_eq!(token.token.len(), 64, "256 bits as hex");
    assert!(token.token.chars().all(|c| c.is_ascii_hexdigit()));
    let expires: jiff::Timestamp = issued.expires_at.parse().unwrap();
    let t0: jiff::Timestamp = server::T0.parse().unwrap();
    assert!(expires.duration_since(t0) <= jiff::SignedDuration::from_secs(120));
    assert!(
        confirm_frame(&mut other_ws, QUIET).await.is_none(),
        "another session never sees the token"
    );
    unchanged(&rig, &ask.id, &before);

    let r = resolve(&rig, &s, &ask.id, &raise_body_with(RI, &token.token)).await;
    assert_eq!(r.status, 200, "{}", r.text());
    let it = item(&rig, &ask.id);
    assert_eq!(it.status, "resolved");
    assert_eq!(it.decision, Some(Decision::RaiseOnce));
    let raised = raises(&rig);
    assert_eq!(raised.len(), 1);
    assert_eq!(raised[0].raised_to_micro, RI);
    let steps = rig
        .store
        .as_ref()
        .unwrap()
        .reader()
        .unwrap()
        .steps(&run)
        .unwrap();
    assert_eq!(steps[0].status, "running");
    let entries = audit(&rig);
    for action in ["budget.raised", "inbox.resolved"] {
        let e: Vec<_> = entries.iter().filter(|e| e["action"] == action).collect();
        assert_eq!(e.len(), 1, "{action}");
        assert_eq!(e[0]["actor"]["kind"], "human", "{action}");
    }
    let log = serde_json::to_string(&entries).unwrap();
    assert!(!log.contains(&token.token), "the token is never audited");

    // The shared replay holds no token frame.
    let mut replay = rig.events_with_session(&s, Some(0)).await;
    let frames = text_frames(&mut replay, QUIET).await;
    for f in &frames {
        assert!(!f.contains("confirm.token"), "{f}");
        assert!(!f.contains(&token.token), "{f}");
    }
}

/// Matrix row "Raise once, step 1" (no live socket): 409
/// `websocket-required`, nothing written.
#[tokio::test]
async fn raise_once_without_a_live_socket_is_refused() {
    let rig = with_project_writer().await;
    let (_run, ask) = budget_ask_on(&rig, "wf").await;
    let s = rig.sign_in().await;
    let before = audit(&rig);

    let r = resolve(&rig, &s, &ask.id, &raise_body(RI)).await;
    envelope(&r, 409, "websocket-required");
    unchanged(&rig, &ask.id, &before);

    // A socket opened and closed again is no live socket either.
    let ws = rig.events_with_session(&s, None).await;
    ws.close().await;
    tokio::time::sleep(Duration::from_millis(200)).await;
    let r = resolve(&rig, &s, &ask.id, &raise_body(RI)).await;
    envelope(&r, 409, "websocket-required");
    unchanged(&rig, &ask.id, &before);
}

/// Matrix row "Raise once, step 1" (amount and state refusals): at or
/// under the cap, under spend + reservation, an item no longer open — each
/// refused in words, no token frame, nothing written.
#[tokio::test]
async fn step_one_refuses_amounts_that_do_not_admit_the_call() {
    let rig = with_project_writer().await;
    let (_run, ask) = budget_ask_on(&rig, "wf").await;
    let s = rig.sign_in().await;
    let mut ws = rig.events_with_session(&s, None).await;
    let before = audit(&rig);
    for bad in [CAP, CAP - 1, RI - 1] {
        let r = resolve(&rig, &s, &ask.id, &raise_body(bad)).await;
        refused_in_words(&r);
        assert!(confirm_frame(&mut ws, QUIET).await.is_none(), "{bad}");
        unchanged(&rig, &ask.id, &before);
    }
    let r = resolve(&rig, &s, &ask.id, r#"{"decision":"raise_once"}"#).await;
    refused_in_words(&r);
    unchanged(&rig, &ask.id, &before);

    let r = resolve(&rig, &s, &ask.id, LEAVE).await;
    assert_eq!(r.status, 200, "{}", r.text());
    let r = resolve(&rig, &s, &ask.id, &raise_body(RI)).await;
    refused_in_words(&r);
    assert!(confirm_frame(&mut ws, QUIET).await.is_none());
    assert!(raises(&rig).is_empty());
}

/// Matrix row "Token refusals": a token presented again after its use.
#[tokio::test]
async fn a_replayed_token_is_refused() {
    let rig = with_project_writer().await;
    let (_run, ask) = budget_ask_on(&rig, "wf").await;
    let s = rig.sign_in().await;
    let mut ws = rig.events_with_session(&s, None).await;
    let (_, token) = issue(&rig, &s, &mut ws, &ask.id, RI).await;
    let body = raise_body_with(RI, &token.token);
    assert_eq!(resolve(&rig, &s, &ask.id, &body).await.status, 200);

    let r = resolve(&rig, &s, &ask.id, &body).await;
    envelope(&r, 403, "confirm-token-invalid");
    assert_eq!(raises(&rig).len(), 1);
}

/// Matrix row "Token refusals": older than 2 minutes on the server clock;
/// the token is consumed by the refused presentation.
#[tokio::test]
async fn an_expired_token_is_refused_and_consumed() {
    let rig = with_project_writer().await;
    let (_run, ask) = budget_ask_on(&rig, "wf").await;
    let s = rig.sign_in().await;
    let mut ws = rig.events_with_session(&s, None).await;
    let (_, token) = issue(&rig, &s, &mut ws, &ask.id, RI).await;
    let before = audit(&rig);
    rig.clock
        .advance(secs(120) + jiff::SignedDuration::from_millis(1));

    let body = raise_body_with(RI, &token.token);
    let r = resolve(&rig, &s, &ask.id, &body).await;
    envelope(&r, 403, "confirm-token-invalid");
    unchanged(&rig, &ask.id, &before);
    rig.clock.set(server::T0);
    let r = resolve(&rig, &s, &ask.id, &body).await;
    envelope(&r, 403, "confirm-token-invalid");
    unchanged(&rig, &ask.id, &before);
}

/// Matrix row "Token refusals": the token presented for another item or
/// another amount is refused, writes nothing and is consumed (the exact
/// request then fails too).
#[tokio::test]
async fn a_token_for_another_request_is_refused_and_consumed() {
    let rig = with_project_writer().await;
    let (_r1, a) = budget_ask_on(&rig, "wf").await;
    let (_r2, b) = budget_ask_on(&rig, "wf-second").await;
    let s = rig.sign_in().await;
    let mut ws = rig.events_with_session(&s, None).await;
    let before = audit(&rig);

    // Another item.
    let (_, token) = issue(&rig, &s, &mut ws, &a.id, RI).await;
    let r = resolve(&rig, &s, &b.id, &raise_body_with(RI, &token.token)).await;
    envelope(&r, 403, "confirm-token-invalid");
    unchanged(&rig, &b.id, &before);
    let r = resolve(&rig, &s, &a.id, &raise_body_with(RI, &token.token)).await;
    envelope(&r, 403, "confirm-token-invalid");
    unchanged(&rig, &a.id, &before);

    // Another amount.
    let (_, token) = issue(&rig, &s, &mut ws, &a.id, RI).await;
    let r = resolve(&rig, &s, &a.id, &raise_body_with(RI + 1, &token.token)).await;
    envelope(&r, 403, "confirm-token-invalid");
    unchanged(&rig, &a.id, &before);
    let r = resolve(&rig, &s, &a.id, &raise_body_with(RI, &token.token)).await;
    envelope(&r, 403, "confirm-token-invalid");
    unchanged(&rig, &a.id, &before);

    // Another decision: Leave stopped carrying the token is no Raise once.
    let (_, token) = issue(&rig, &s, &mut ws, &a.id, RI).await;
    let leave_with =
        serde_json::json!({"decision": "leave_stopped", "confirmToken": token.token}).to_string();
    let r = resolve(&rig, &s, &a.id, &leave_with).await;
    refused_in_words(&r);
    unchanged(&rig, &a.id, &before);
    let r = resolve(&rig, &s, &a.id, &raise_body_with(RI, &token.token)).await;
    envelope(&r, 403, "confirm-token-invalid");
    unchanged(&rig, &a.id, &before);
}

/// Matrix row "Token refusals": another UI session presenting the token.
#[tokio::test]
async fn a_token_from_another_session_is_refused() {
    let rig = with_project_writer().await;
    let (_run, ask) = budget_ask_on(&rig, "wf").await;
    let s = rig.sign_in().await;
    let thief = rig.sign_in().await;
    let mut ws = rig.events_with_session(&s, None).await;
    let _thief_ws = rig.events_with_session(&thief, None).await;
    let (_, token) = issue(&rig, &s, &mut ws, &ask.id, RI).await;
    let before = audit(&rig);

    let r = resolve(&rig, &thief, &ask.id, &raise_body_with(RI, &token.token)).await;
    envelope(&r, 403, "confirm-token-invalid");
    unchanged(&rig, &ask.id, &before);
    let r = resolve(&rig, &s, &ask.id, &raise_body_with(RI, &token.token)).await;
    envelope(&r, 403, "confirm-token-invalid");
    unchanged(&rig, &ask.id, &before);
}

/// Matrix row "Token refusals": the socket the token was sent on closed.
#[tokio::test]
async fn a_token_whose_socket_closed_is_refused() {
    let rig = with_project_writer().await;
    let (_run, ask) = budget_ask_on(&rig, "wf").await;
    let s = rig.sign_in().await;
    let mut ws = rig.events_with_session(&s, None).await;
    let (_, token) = issue(&rig, &s, &mut ws, &ask.id, RI).await;
    ws.close().await;
    tokio::time::sleep(Duration::from_millis(200)).await;
    // A new socket of the same session does not revive it.
    let _again = rig.events_with_session(&s, None).await;
    let before = audit(&rig);

    let r = resolve(&rig, &s, &ask.id, &raise_body_with(RI, &token.token)).await;
    envelope(&r, 403, "confirm-token-invalid");
    unchanged(&rig, &ask.id, &before);
}

/// Matrix row "Token refusals": a valid token sent with the CLI token is
/// the guard's `ui-class-only`; nothing written.
#[tokio::test]
async fn a_token_sent_with_the_cli_token_is_refused_by_the_guard() {
    let rig = with_project_writer().await;
    let (_run, ask) = budget_ask_on(&rig, "wf").await;
    let s = rig.sign_in().await;
    let mut ws = rig.events_with_session(&s, None).await;
    let (_, token) = issue(&rig, &s, &mut ws, &ask.id, RI).await;
    let before = audit(&rig);

    let r = rig
        .send(
            "POST",
            &resolve_path(&ask.id),
            &[(TOKEN_HEADER, rig.token())],
            &raise_body_with(RI, &token.token),
        )
        .await;
    envelope(&r, 403, "ui-class-only");
    unchanged(&rig, &ask.id, &before);
    let refused: Vec<_> = audit(&rig)
        .into_iter()
        .filter(|e| e["action"] == "api.refused")
        .collect();
    assert!(!refused.is_empty(), "the refusal is audited");
    let text = serde_json::to_string(&refused).unwrap();
    assert!(
        !text.contains(&rig.token()),
        "no header value audited: {text}"
    );
    assert!(!text.contains(&token.token), "{text}");

    // Review: the refused presentation consumed the token, so its own
    // session cannot use it afterwards.
    let r = resolve(&rig, &s, &ask.id, &raise_body_with(RI, &token.token)).await;
    envelope(&r, 403, "confirm-token-invalid");
    assert!(raises(&rig).is_empty());
}

/// Owner answer Q3 (2026-12-12): a week cap's Raise once lifts it for all
/// runs of the workflow until the week's last day, and the confirm step
/// says so, naming that date; the words are `am_store::raise_once_reach`.
#[tokio::test]
async fn the_confirm_step_says_a_week_raise_lifts_the_cap_for_all_runs_until_its_end() {
    let rig = with_project_writer().await;
    let (run, ask) = budget_ask_with(
        &rig,
        "wf-week",
        am_store::WorkflowCaps {
            per_week: Some(CAP),
            ..budget_run::no_workflow_caps()
        },
    )
    .await;
    let breach = rig
        .store
        .as_ref()
        .unwrap()
        .reader()
        .unwrap()
        .budget_breaches(&run)
        .unwrap()
        .into_iter()
        .find(|b| b.item_id == ask.id)
        .expect("the breach");
    assert_eq!(breach.scope, "workflow_week");
    let s = rig.sign_in().await;
    let mut ws = rig.events_with_session(&s, None).await;

    let (issued, _token) = issue(&rig, &s, &mut ws, &ask.id, RI).await;

    let end: jiff::civil::Date = breach
        .period
        .parse::<jiff::civil::Date>()
        .unwrap()
        .checked_add(jiff::Span::new().days(6))
        .unwrap();
    assert!(
        issued.words.contains("all runs of the workflow `wf-week`"),
        "{}",
        issued.words
    );
    assert!(
        issued.words.contains(&format!("until the end of {end}")),
        "{}",
        issued.words
    );
    assert_eq!(issued.words, am_store::raise_once_reach(&breach));
}
