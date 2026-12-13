//! Story 4.3's addition to the Inbox server rig (`support/server.rs` as
//! `crate::server`, `support/inbox.rs` as `crate::inbox`, and the budget
//! rigs `crate::support`, `crate::budget`, `crate::budget_run`): a Budget
//! ask on the served project, the Raise once bodies, and a reader of the
//! private `confirm.token` frame on a session's own WebSocket.
//!
//! The API these tests pin (tester, 2026-12-12; the plan's Code Map),
//! beside `support/budget_ask.rs`:
//!
//! ```text
//! POST /api/v1/inbox/{id}/resolve (UI class)
//!   {"decision":"leave_stopped"}                         -> 200 ResolutionDto
//!   {"decision":"raise_once","raiseToMicro":N}           -> 202 am_api::ConfirmIssuedDto
//!       nothing written; one text frame on the asking session's latest live socket only:
//!       {"kind":"confirm.token","data": am_api::ConfirmTokenDto}   (no `seq`)
//!       no live socket of that session -> 409 `websocket-required`
//!   {"decision":"raise_once","raiseToMicro":N,"confirmToken":T} -> 200; any token
//!       mismatch (replayed, > 2 min by the server clock, another item / decision /
//!       amount, another session, its socket closed) -> 403 `confirm-token-invalid`,
//!       nothing written, the token consumed; the CLI token -> 403 `ui-class-only`
//! am_api::ResolveBody { .., raise_to_micro: Option<i64>, confirm_token: Option<String> }
//! am_api::ConfirmIssuedDto { request_id: String, expires_at: String, words: String } // camelCase
//!   `words` (owner answer Q3): how far the raise reaches, `am_store::raise_once_reach`
//! am_api::ConfirmTokenDto { request_id, item_id, token, expires_at: String } // camelCase
//! the token: 64 lowercase hex characters (secret::random_hex(32)), never in the shared
//!   event replay (`since=0`), never in the audit log
//! every refused state-changing request with a project writer: audit `api.refused`
//!   {method, route, code} as System(server), no header values
//! ```
#![allow(dead_code)]

use std::collections::BTreeMap;
use std::time::Duration;

use am_store::{Budgets, InboxItemRow, WorkflowCaps};
use serde_json::{Value, json};

use crate::budget_run::{capped_plan, no_workflow_caps, paying, priced_step, run_from};
use crate::inbox::resolve;
use crate::server::{Resp, Rig, Session, Ws};

/// One call's reservation (0.1 EUR) and the run cap it breaches (0.05).
pub const R: u32 = 100_000;
pub const RI: i64 = R as i64;
pub const CAP: i64 = RI / 2;

/// A run of `workflow` on the rig's project stopped at its run cap with
/// one open Budget ask: the run id and the ask.
pub async fn budget_ask_on(rig: &Rig, workflow: &str) -> (String, InboxItemRow) {
    budget_ask_with(
        rig,
        workflow,
        WorkflowCaps {
            per_run: Some(CAP),
            ..no_workflow_caps()
        },
    )
    .await
}

/// The same, stopped at whichever of `caps` breaches first (owner answer
/// Q3: a week cap's ask).
pub async fn budget_ask_with(
    rig: &Rig,
    workflow: &str,
    caps: WorkflowCaps,
) -> (String, InboxItemRow) {
    let store = rig.store.as_ref().expect("a project");
    let budgets = Budgets {
        company_week: None,
        workflows: BTreeMap::from([(workflow.to_string(), caps)]),
        seats: BTreeMap::new(),
        chain: None,
    };
    let mut plan = capped_plan(
        vec![priced_step(
            "work",
            "seat-a",
            R,
            paying("never said", R as u64),
        )],
        budgets,
    );
    plan.workflow = workflow.into();
    let outcome = run_from(store, &plan, "manual").await;
    assert_eq!(outcome.status, "waiting_human", "{outcome:?}");
    let items = store
        .reader()
        .unwrap()
        .inbox_items(&outcome.run_id)
        .unwrap();
    let ask = items
        .into_iter()
        .find(|i| i.kind == am_domain::InboxKind::BudgetAsk)
        .expect("a Budget ask");
    (outcome.run_id, ask)
}

/// Story 4.31 (DR-327): every Raise once carries its amount typed twice.
pub fn raise_body(amount: i64) -> String {
    json!({"decision": "raise_once", "raiseToMicro": amount, "retypedRaiseToMicro": amount})
        .to_string()
}

pub fn raise_body_with(amount: i64, token: &str) -> String {
    json!({
        "decision": "raise_once",
        "raiseToMicro": amount,
        "retypedRaiseToMicro": amount,
        "confirmToken": token,
    })
    .to_string()
}

pub const LEAVE: &str = r#"{"decision":"leave_stopped"}"#;

/// Reads text frames until one is `{"kind":"confirm.token",..}` (within
/// `wait`); every other frame is skipped. `None` on close or timeout.
pub async fn confirm_frame(ws: &mut Ws, wait: Duration) -> Option<Value> {
    let deadline = tokio::time::Instant::now() + wait;
    loop {
        let left = deadline.saturating_duration_since(tokio::time::Instant::now());
        let (op, payload) = ws.next_frame(left).await?;
        match op {
            0x1 => {
                let v: Value = serde_json::from_slice(&payload).unwrap();
                if v["kind"] == "confirm.token" {
                    return Some(v);
                }
            }
            0x8 => return None,
            _ => {}
        }
    }
}

/// Every text frame's raw text within `wait`.
pub async fn text_frames(ws: &mut Ws, wait: Duration) -> Vec<String> {
    let deadline = tokio::time::Instant::now() + wait;
    let mut out = Vec::new();
    loop {
        let left = deadline.saturating_duration_since(tokio::time::Instant::now());
        match ws.next_frame(left).await {
            Some((0x1, p)) => out.push(String::from_utf8_lossy(&p).into_owned()),
            Some((0x8, _)) | None => return out,
            Some(_) => {}
        }
    }
}

/// Step 1 of Raise once on `item` to `amount`: the 202's answer and the
/// token frame's data read from `ws` (the session's live socket).
pub async fn issue(
    rig: &Rig,
    s: &Session,
    ws: &mut Ws,
    item: &str,
    amount: i64,
) -> (am_api::ConfirmIssuedDto, am_api::ConfirmTokenDto) {
    let r = resolve(rig, s, item, &raise_body(amount)).await;
    assert_eq!(r.status, 202, "{}", r.text());
    let issued: am_api::ConfirmIssuedDto = serde_json::from_str(&r.body).unwrap();
    let frame = confirm_frame(ws, Duration::from_secs(5))
        .await
        .expect("the confirm.token frame on the asking socket");
    assert!(
        frame.get("seq").is_none(),
        "a private frame has no seq: {frame}"
    );
    let token: am_api::ConfirmTokenDto = serde_json::from_value(frame["data"].clone()).unwrap();
    (issued, token)
}

/// The response is a refusal in words (4xx with the one envelope).
pub fn refused_in_words(r: &Resp) {
    assert!((400..500).contains(&r.status), "{}", r.text());
    let v: Value = serde_json::from_str(&r.body).unwrap_or_else(|e| panic!("{e}: {}", r.text()));
    assert!(
        v["message"].as_str().is_some_and(|m| !m.trim().is_empty()),
        "{}",
        r.body
    );
}
