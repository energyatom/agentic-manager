//! Trust test, RULE-10 / RULE-15 (epic 4 story 8; AD-13, AD-15, AD-20,
//! AD-28): Approve once of an external-effect call is UI class and needs
//! story 4.3's WebSocket-bound confirm token. The first call makes the
//! server send a single-use token over the asking session's live socket
//! (202, nothing written, nothing run); the second carries it (200): the
//! item is resolved `approve_once` as a person and the server runs the
//! stored arguments, byte for byte, once. The CLI token is the guard's
//! `ui-class-only`; no live socket is `websocket-required`; another
//! session's, a closed socket's, an expired or a replayed token is
//! `confirm-token-invalid`; nothing runs on any refusal. Deny is answered
//! over the same route and never runs the call. While Stop everything
//! holds, Approve once is refused. The item's detail shows the payload.
//!
//! On 3.2's server rig with the project's writer; FakeLlm and FakeClock
//! only; no network beyond 127.0.0.1. Written before the code exists.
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

#[path = "support/approval.rs"]
mod approval;

#[path = "support/approval_server.rs"]
mod approval_server;

use std::time::Duration;

use am_domain::Decision;
use am_engine::scheduler::UnsavedStop;
use am_testkit::ExternalTool;
use approval::{ARGS, FIRST};
use approval_server::*;
use confirm::{confirm_frame, refused_in_words};
use inbox::{item_path, resolve, resolve_path};
use server::{Rig, Session, TOKEN_HEADER, Ws, envelope, secs};

const QUIET: Duration = Duration::from_millis(400);

fn reader(rig: &Rig) -> am_store::Reader {
    rig.store.as_ref().unwrap().reader().unwrap()
}

fn status_of(rig: &Rig, item: &str) -> String {
    reader(rig).tool_approval(item).unwrap().unwrap().status
}

/// Step 1 of Approve once: the 202 and the token from the asking socket.
async fn issue(rig: &Rig, s: &Session, ws: &mut Ws, item: &str) -> am_api::ConfirmTokenDto {
    let r = resolve(rig, s, item, APPROVE).await;
    assert_eq!(r.status, 202, "{}", r.text());
    let issued: am_api::ConfirmIssuedDto = serde_json::from_str(&r.body).unwrap();
    assert!(
        issued.words.contains(ExternalTool::NAME),
        "{}",
        issued.words
    );
    let frame = confirm_frame(ws, Duration::from_secs(5))
        .await
        .expect("the confirm.token frame");
    let token: am_api::ConfirmTokenDto = serde_json::from_value(frame["data"].clone()).unwrap();
    assert_eq!(token.item_id, item);
    token
}

#[tokio::test]
async fn the_item_detail_shows_the_exact_payload() {
    let (rig, _tool) = with_tool().await;
    let (_run, item) = held_on(&rig).await;
    let s = rig.sign_in().await;
    let r = rig.get(&item_path(&item.id), &s.auth()).await;
    assert_eq!(r.status, 200, "{}", r.text());
    let d: am_api::InboxItemDetailDto = serde_json::from_str(&r.body).unwrap();
    let a = d.approval.expect("the approval payload");
    assert_eq!(a.tool, ExternalTool::NAME);
    assert_eq!(a.host.as_deref(), Some(ExternalTool::HOST));
    assert_eq!(a.arguments_json, ARGS);
    assert_eq!(a.size_bytes, ARGS.len() as i64);
    assert_eq!(a.first_record.as_deref(), Some(FIRST));
    assert_eq!(a.status, "held");
}

#[tokio::test]
async fn approve_once_is_a_two_call_exchange_and_runs_the_stored_bytes_once() {
    let (rig, tool) = with_tool().await;
    let (run, item) = held_on(&rig).await;
    let s = rig.sign_in().await;
    let other = rig.sign_in().await;
    let mut ws = rig.events_with_session(&s, None).await;
    let mut other_ws = rig.events_with_session(&other, None).await;

    let token = issue(&rig, &s, &mut ws, &item.id).await;
    assert!(confirm_frame(&mut other_ws, QUIET).await.is_none());
    assert_eq!(status_of(&rig, &item.id), "held", "step 1 writes nothing");
    assert!(tool.calls().is_empty());

    let r = resolve(&rig, &s, &item.id, &approve_with(&token.token)).await;
    assert_eq!(r.status, 200, "{}", r.text());
    assert_eq!(tool.calls(), vec![ARGS.to_string()], "byte-identical, once");
    let it = reader(&rig).inbox_item(&item.id).unwrap().unwrap();
    assert_eq!(it.decision, Some(Decision::ApproveOnce));
    assert!(
        it.resolved_by
            .as_deref()
            .is_some_and(|a| a.contains("\"kind\":\"human\""))
    );
    assert_eq!(status_of(&rig, &item.id), "done");
    // The run does not go on by itself (AD-8): `agentic resume` continues it.
    let steps = reader(&rig).steps(&run).unwrap();
    assert_eq!(steps[0].status, "running");
    let log = serde_json::to_string(&support::audit(&reader(&rig))).unwrap();
    assert!(!log.contains(&token.token));
    assert!(
        !log.contains("someone@effect.invalid"),
        "no arguments audited"
    );

    // Replayed: refused, nothing runs again.
    let r = resolve(&rig, &s, &item.id, &approve_with(&token.token)).await;
    assert!((400..500).contains(&r.status), "{}", r.text());
    assert_eq!(tool.calls().len(), 1);
}

#[tokio::test]
async fn the_cli_token_and_a_missing_socket_are_refused_and_nothing_runs() {
    let (rig, tool) = with_tool().await;
    let (_run, item) = held_on(&rig).await;
    for body in [
        APPROVE.to_string(),
        approve_with(&"a".repeat(64)),
        DENY.to_string(),
    ] {
        let r = rig
            .send(
                "POST",
                &resolve_path(&item.id),
                &[(TOKEN_HEADER, rig.token())],
                &body,
            )
            .await;
        envelope(&r, 403, "ui-class-only");
    }
    let s = rig.sign_in().await;
    let r = resolve(&rig, &s, &item.id, APPROVE).await;
    envelope(&r, 409, "websocket-required");
    // No token at all on a second call is no confirmation either.
    let mut ws = rig.events_with_session(&s, None).await;
    let _ = issue(&rig, &s, &mut ws, &item.id).await;
    let r = resolve(&rig, &s, &item.id, &approve_with("")).await;
    assert!((400..500).contains(&r.status), "{}", r.text());
    assert_eq!(status_of(&rig, &item.id), "held");
    assert!(tool.calls().is_empty());
}

#[tokio::test]
async fn another_sessions_a_closed_sockets_and_an_expired_token_are_refused() {
    let (rig, tool) = with_tool().await;
    let (_run, item) = held_on(&rig).await;
    let s = rig.sign_in().await;
    let thief = rig.sign_in().await;
    let _thief_ws = rig.events_with_session(&thief, None).await;

    // Another session.
    let mut ws = rig.events_with_session(&s, None).await;
    let token = issue(&rig, &s, &mut ws, &item.id).await;
    let r = resolve(&rig, &thief, &item.id, &approve_with(&token.token)).await;
    envelope(&r, 403, "confirm-token-invalid");

    // Expired.
    let token = issue(&rig, &s, &mut ws, &item.id).await;
    rig.clock.advance(secs(121));
    let r = resolve(&rig, &s, &item.id, &approve_with(&token.token)).await;
    envelope(&r, 403, "confirm-token-invalid");
    rig.clock.set(server::T0);

    // Its socket closed.
    let token = issue(&rig, &s, &mut ws, &item.id).await;
    ws.close().await;
    tokio::time::sleep(Duration::from_millis(200)).await;
    let _again = rig.events_with_session(&s, None).await;
    let r = resolve(&rig, &s, &item.id, &approve_with(&token.token)).await;
    envelope(&r, 403, "confirm-token-invalid");

    assert_eq!(status_of(&rig, &item.id), "held");
    assert!(tool.calls().is_empty());
}

#[tokio::test]
async fn deny_over_the_ui_route_never_runs_the_call() {
    let (rig, tool) = with_tool().await;
    let (run, item) = held_on(&rig).await;
    let s = rig.sign_in().await;
    let r = resolve(&rig, &s, &item.id, DENY).await;
    assert_eq!(r.status, 200, "{}", r.text());
    let it = reader(&rig).inbox_item(&item.id).unwrap().unwrap();
    assert_eq!(it.decision, Some(Decision::Deny));
    assert_eq!(status_of(&rig, &item.id), "denied");
    assert_eq!(reader(&rig).steps(&run).unwrap()[0].status, "running");
    assert!(tool.calls().is_empty());
    // Approve once after a Deny is refused.
    let mut ws = rig.events_with_session(&s, None).await;
    let r = resolve(&rig, &s, &item.id, APPROVE).await;
    refused_in_words(&r);
    assert!(confirm_frame(&mut ws, QUIET).await.is_none());
    assert!(tool.calls().is_empty());
}

#[tokio::test]
async fn stop_everything_holds_approve_once() {
    let (rig, tool) = with_tool().await;
    let (_run, item) = held_on(&rig).await;
    let s = rig.sign_in().await;
    let mut ws = rig.events_with_session(&s, None).await;
    let token = issue(&rig, &s, &mut ws, &item.id).await;
    rig.store
        .as_ref()
        .unwrap()
        .writer()
        .exec(
            support::owner(),
            am_store::WriteCommand::SetGlobalStop { nonce: None },
        )
        .unwrap();

    // Story 12.40: a saved stop is answered in the words it always was.
    let as_before = |r: &server::Resp| {
        envelope(r, 409, "stop-holds");
        let said: serde_json::Value = serde_json::from_str(&r.body).unwrap();
        assert_eq!(
            said["message"],
            "Stop everything holds, so no external-effect call is approved or run until it is released. Nothing was written."
        );
        assert_eq!(
            said["fix"],
            "Release Stop everything in the app, then approve the call again."
        );
    };
    let r = resolve(&rig, &s, &item.id, &approve_with(&token.token)).await;
    as_before(&r);
    assert_eq!(status_of(&rig, &item.id), "held");
    assert!(tool.calls().is_empty());
    let r = resolve(&rig, &s, &item.id, APPROVE).await;
    as_before(&r);
    assert!(tool.calls().is_empty());
}

// ------------------------- story 12.40: a stop that could not be saved

fn sql(rig: &Rig, text: &str) {
    let db = rusqlite::Connection::open(rig.runtime.as_ref().unwrap().state_db()).unwrap();
    db.execute_batch(text).unwrap();
}

/// Refused because of a stop that could not be saved: the words name the
/// restart that ends it, and no release.
fn waits_for_the_restart(r: &server::Resp) {
    envelope(r, 409, "stop-holds");
    let said: serde_json::Value = serde_json::from_str(&r.body).unwrap();
    let message = said["message"].as_str().unwrap();
    for words in [
        "in force now",
        "could not be saved",
        "will not hold after a restart",
        "Nothing was written",
    ] {
        assert!(message.contains(words), "`{words}` in: {message}");
    }
    let fix = said["fix"].as_str().unwrap();
    assert!(fix.contains("Restart `agentic serve`"), "{fix}");
    assert!(!r.body.to_lowercase().contains("release"), "{}", r.body);
}

fn still_open(rig: &Rig, item: &str) {
    assert_eq!(status_of(rig, item), "held");
    let it = reader(rig).inbox_item(item).unwrap().unwrap();
    assert_eq!((it.status.as_str(), it.decision), ("open", None));
}

/// Stop all in the app, its flag not written: Approve once is refused before
/// any token, and after a restart it works.
#[tokio::test]
async fn a_stop_that_could_not_be_saved_holds_approve_once_until_a_restart() {
    let (rig, tool) = with_tool().await;
    let s = rig.sign_in().await;
    sql(
        &rig,
        "CREATE TRIGGER no_stop BEFORE INSERT ON global_stop
         BEGIN SELECT RAISE(ABORT, 'test fault: this commit fails'); END;",
    );
    let r = rig
        .send("POST", "/api/v1/stop", &[(TOKEN_HEADER, rig.token())], "{}")
        .await;
    envelope(&r, 500, "stop-not-persisted");
    // The stop closed what waited then; this is asked after it.
    let (_run, item) = held_on(&rig).await;

    let mut ws = rig.events_with_session(&s, None).await;
    let r = resolve(&rig, &s, &item.id, APPROVE).await;
    waits_for_the_restart(&r);
    assert!(confirm_frame(&mut ws, QUIET).await.is_none(), "no token");
    still_open(&rig, &item.id);
    assert!(tool.calls().is_empty());

    let tools = am_engine::run::approval_tools_with(tool.clone());
    let rig = restarted(rig, tools).await;
    let s = rig.sign_in().await;
    let mut ws = rig.events_with_session(&s, None).await;
    let token = issue(&rig, &s, &mut ws, &item.id).await;
    let r = resolve(&rig, &s, &item.id, &approve_with(&token.token)).await;
    assert_eq!(r.status, 200, "{}", r.text());
    assert_eq!(tool.calls(), vec![ARGS.to_string()]);
}

/// The second step too: a token given before the stop approves nothing. Deny
/// still works.
#[tokio::test]
async fn a_token_given_before_a_stop_that_could_not_be_saved_approves_nothing() {
    let tool = ExternalTool::new();
    let unsaved = UnsavedStop::default();
    let rig = with_hold(
        am_engine::run::approval_tools_with(tool.clone()),
        inbox::FakePin::new(inbox::PINNED),
        unsaved.clone(),
    )
    .await;
    let (_run, item) = held_on(&rig).await;
    let s = rig.sign_in().await;
    let mut ws = rig.events_with_session(&s, None).await;
    let token = issue(&rig, &s, &mut ws, &item.id).await;
    unsaved.hold();

    let r = resolve(&rig, &s, &item.id, &approve_with(&token.token)).await;
    waits_for_the_restart(&r);
    still_open(&rig, &item.id);
    assert!(tool.calls().is_empty());

    // With a saved stop too, both ends are named.
    rig.store
        .as_ref()
        .unwrap()
        .writer()
        .exec(
            support::owner(),
            am_store::WriteCommand::SetGlobalStop { nonce: None },
        )
        .unwrap();
    let r = resolve(&rig, &s, &item.id, APPROVE).await;
    envelope(&r, 409, "stop-holds");
    let said: serde_json::Value = serde_json::from_str(&r.body).unwrap();
    let message = said["message"].as_str().unwrap();
    assert!(message.contains("until it is released"), "{message}");
    assert!(message.contains("could not be saved"), "{message}");
    let fix = said["fix"].as_str().unwrap();
    assert!(
        fix.contains("Release") && fix.contains("restart `agentic serve`"),
        "{fix}"
    );
    still_open(&rig, &item.id);

    // Deny still works while both hold.
    let r = resolve(&rig, &s, &item.id, DENY).await;
    assert_eq!(r.status, 200, "{}", r.text());
    assert_eq!(status_of(&rig, &item.id), "denied");
    assert!(tool.calls().is_empty());
}

/// The pin check, at whose `at`th call a stop that cannot be saved lands.
struct StopLands {
    at: usize,
    asked: std::sync::atomic::AtomicUsize,
    unsaved: UnsavedStop,
}

impl am_server::PinCheck for StopLands {
    fn current_snapshot(&self) -> Result<String, String> {
        let asked = self.asked.fetch_add(1, std::sync::atomic::Ordering::SeqCst) + 1;
        if asked == self.at {
            self.unsaved.hold();
        }
        Ok(inbox::PINNED.to_string())
    }
}

async fn landing(at: usize) -> (Rig, std::sync::Arc<ExternalTool>) {
    let tool = ExternalTool::new();
    let unsaved = UnsavedStop::default();
    let pin = std::sync::Arc::new(StopLands {
        at,
        asked: Default::default(),
        unsaved: unsaved.clone(),
    });
    let tools = am_engine::run::approval_tools_with(tool.clone());
    (with_hold(tools, pin, unsaved).await, tool)
}

/// The stop lands after the approval was recorded and before the call
/// begins: the call is given back to the person, not run.
#[tokio::test]
async fn an_approved_call_does_not_begin_once_an_unsaved_stop_holds() {
    let (rig, tool) = landing(3).await;
    let (run, item) = held_on(&rig).await;
    let s = rig.sign_in().await;
    let mut ws = rig.events_with_session(&s, None).await;
    let token = issue(&rig, &s, &mut ws, &item.id).await;
    let r = resolve(&rig, &s, &item.id, &approve_with(&token.token)).await;
    assert_eq!(r.status, 200, "{}", r.text());
    let said: serde_json::Value = serde_json::from_str(&r.body).unwrap();
    assert_eq!(said["applied"], false, "{said}");
    assert!(tool.calls().is_empty(), "nothing is sent");
    assert_eq!(status_of(&rig, &item.id), "returned");
    let failures = reader(&rig)
        .inbox_items(&run)
        .unwrap()
        .into_iter()
        .filter(|i| i.kind == am_domain::InboxKind::Failure)
        .count();
    assert_eq!(failures, 1);
}

/// An approval the store refuses while the hold landed is told as the stop.
#[tokio::test]
async fn an_approval_that_is_not_written_while_the_stop_lands_names_the_stop() {
    let (rig, tool) = landing(2).await;
    let (_run, item) = held_on(&rig).await;
    let s = rig.sign_in().await;
    let mut ws = rig.events_with_session(&s, None).await;
    let token = issue(&rig, &s, &mut ws, &item.id).await;
    sql(
        &rig,
        "CREATE TRIGGER no_approval BEFORE UPDATE ON tool_approvals
         BEGIN SELECT RAISE(ABORT, 'test fault: this commit fails'); END;",
    );
    let r = resolve(&rig, &s, &item.id, &approve_with(&token.token)).await;
    waits_for_the_restart(&r);
    still_open(&rig, &item.id);
    assert!(tool.calls().is_empty());
}

/// Question 6 (added after the red run): arguments holding a value shaped
/// like a key are hidden by the redaction layer wherever the app shows
/// them, so they cannot be shown exactly and Approve once is refused
/// before any token; Deny still works. A canary value, never a real key.
#[tokio::test]
async fn arguments_the_app_cannot_show_exactly_are_not_approved() {
    let (rig, tool) = with_tool().await;
    let canary = ["sk-ant-", "api03-c4nary0000000000"].concat();
    let args = format!("{{\"to\":\"someone@effect.invalid\",\"note\":\"{canary}\"}}");
    let (_run, item) =
        approval::held(rig.store.as_ref().unwrap(), &args, ExternalTool::new()).await;
    let s = rig.sign_in().await;
    let mut ws = rig.events_with_session(&s, None).await;
    let r = resolve(&rig, &s, &item.id, APPROVE).await;
    refused_in_words(&r);
    assert!(!r.body.contains(&canary), "{}", r.text());
    assert!(confirm_frame(&mut ws, QUIET).await.is_none());
    assert_eq!(status_of(&rig, &item.id), "held");
    let r = resolve(&rig, &s, &item.id, DENY).await;
    assert_eq!(r.status, 200, "{}", r.text());
    assert_eq!(status_of(&rig, &item.id), "denied");
    assert!(tool.calls().is_empty());
}

/// Review round 1 (M2, L1): Approve once is refused before its token is
/// issued, and nothing is written or run, when the server's gate cannot run
/// the call as it was held and shown: its tool reaches another host, the
/// server has no runner for it, or the project's config is no longer the
/// snapshot the run pinned (the grants and limits it was admitted under).
#[tokio::test]
async fn a_call_the_server_cannot_run_as_shown_is_not_approved() {
    let elsewhere = ExternalTool::with_host(Some("elsewhere.invalid"));
    let other_pin = "ff".repeat(32);
    let cases = [
        (
            "another host",
            with(
                am_engine::run::approval_tools_with(elsewhere.clone()),
                inbox::PINNED,
            )
            .await,
        ),
        (
            "no runner",
            with(am_engine::approval::ApprovalTools::shipped(), inbox::PINNED).await,
        ),
        (
            "a changed config",
            with(
                am_engine::run::approval_tools_with(ExternalTool::new()),
                &other_pin,
            )
            .await,
        ),
    ];
    for (case, rig) in cases {
        let (_run, item) = held_on(&rig).await;
        let s = rig.sign_in().await;
        let mut ws = rig.events_with_session(&s, None).await;
        let r = resolve(&rig, &s, &item.id, APPROVE).await;
        refused_in_words(&r);
        assert!(confirm_frame(&mut ws, QUIET).await.is_none(), "{case}");
        assert_eq!(status_of(&rig, &item.id), "held", "{case}");
        let it = reader(&rig).inbox_item(&item.id).unwrap().unwrap();
        assert_eq!(it.status, "open", "{case}");
    }
    assert!(elsewhere.calls().is_empty());
}

/// Review round 2 (medium): the approved call runs in a task of its own,
/// not in the request. A client that leaves while the tool runs does not
/// drop the call: its outcome is still journaled.
#[tokio::test]
async fn a_call_whose_client_left_is_still_journaled() {
    let tool = ExternalTool::delayed(Duration::from_millis(600));
    let rig = with(
        am_engine::run::approval_tools_with(tool.clone()),
        inbox::PINNED,
    )
    .await;
    let (_run, item) = held_on(&rig).await;
    let s = rig.sign_in().await;
    let mut ws = rig.events_with_session(&s, None).await;
    let token = issue(&rig, &s, &mut ws, &item.id).await;
    // The client leaves only once the tool has started: a fixed time could
    // run out before the request reached the call under a loaded machine.
    let started = async {
        while tool.calls().is_empty() {
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
    };
    let body = approve_with(&token.token);
    let left = tokio::time::timeout(Duration::from_secs(30), async {
        tokio::select! {
            _ = resolve(&rig, &s, &item.id, &body) => false,
            _ = started => true,
        }
    })
    .await;
    assert_eq!(left, Ok(true), "the client left while the tool ran");
    let mut status = String::new();
    for _ in 0..3000 {
        status = status_of(&rig, &item.id);
        if status == "done" {
            break;
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    assert_eq!(status, "done", "the outcome is journaled");
    assert_eq!(tool.calls(), vec![ARGS.to_string()]);
}

/// Review round 2 (medium): Stop everything still reaches an approved call
/// whose client left: the call is returned to the person.
#[tokio::test]
async fn stop_everything_reaches_a_call_whose_client_left() {
    let tool = ExternalTool::until_cancelled();
    let rig = with(
        am_engine::run::approval_tools_with(tool.clone()),
        inbox::PINNED,
    )
    .await;
    let (run, item) = held_on(&rig).await;
    let s = rig.sign_in().await;
    let mut ws = rig.events_with_session(&s, None).await;
    let token = issue(&rig, &s, &mut ws, &item.id).await;
    let left = tokio::time::timeout(
        Duration::from_millis(300),
        resolve(&rig, &s, &item.id, &approve_with(&token.token)),
    )
    .await;
    assert!(left.is_err(), "the client left while the tool ran");
    assert_eq!(tool.calls().len(), 1, "the tool began");
    let r = rig
        .send("POST", "/api/v1/stop", &[(TOKEN_HEADER, rig.token())], "{}")
        .await;
    assert_eq!(r.status, 200, "{}", r.text());
    let mut status = String::new();
    for _ in 0..500 {
        status = status_of(&rig, &item.id);
        if status == "returned" {
            break;
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    assert_eq!(status, "returned", "Stop everything reached the call");
    let failures = reader(&rig)
        .inbox_items(&run)
        .unwrap()
        .into_iter()
        .filter(|i| i.kind == am_domain::InboxKind::Failure)
        .count();
    assert_eq!(failures, 1);
}
