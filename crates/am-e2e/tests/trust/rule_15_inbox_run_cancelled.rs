//! RULE-15 trust test (epic 3 story 11; AD-14, AD-15, AD-20, AD-28 as
//! amended 2026-12-02 (R5): "a closed item can never be resolved, answered
//! or applied"; owner, 2026-12-02: "I want the run cancelled and its Inbox
//! item marked "run cancelled" so it can't be approved later"; plan D13):
//! the Inbox route on 3.2's server refuses an item closed by a stop.
//!
//! A run waits at its gate on the server's open project; the owner's
//! direct stop (`agentic stop`'s path, `StopRun` as `Actor::Human`) cancels
//! it and closes its Review item `run_cancelled`. Then, with a full UI
//! session (cookie, CSRF value, matching Origin):
//!
//! - `POST /api/v1/inbox/{id}/resolve` with any decision is 409
//!   `run-cancelled` (AD-14's envelope) and writes nothing: the item, the
//!   steps, the inputs and the audit are as they were;
//! - `GET /api/v1/inbox/{id}` shows `closed: "runCancelled"`;
//! - every `inbox.updated` event for the item carries exactly `{id,
//!   status}` (3.4's condition): never its title, body, payload or the
//!   close.
//!
//! The API pinned here (tester, 2026-12-02; the plan's Code Map):
//!
//! ```text
//! WriteCommand::StopRun { run_id: String, call: Option<StopCall> }   // Actor::Human only
//! am_api::InboxItemDto.closed: Option<String>    // JSON `closed`, "runCancelled"
//! POST /api/v1/inbox/{id}/resolve on a closed item: 409, code `run-cancelled`
//! RunPlan.stopped_by: Actor                      // support's plan() sets owner()
//! ```
//!
//! FakeLlm only; no network beyond 127.0.0.1. Written before the build
//! (tester, 2026-12-02).
#![forbid(unsafe_code)]

#[path = "support/server.rs"]
mod server;

#[path = "support/inbox.rs"]
mod inbox;

#[path = "../engine/support/mod.rs"]
mod support;

use std::collections::BTreeSet;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

use am_api::{EVENT_INBOX_UPDATED, EventDto, InboxItemDetailDto, InboxUpdatedDto};
use am_domain::LlmProvider;
use am_engine::run::{HandOff, RunOutcome, RunPlan, StepPlan, run_plan};
use am_store::WriteCommand;
use inbox::{events_until, item_path, resolve, with_project_writer};
use server::{Rig, assert_no_cors, envelope};
use support::{journal, never, owner, plan, step, texts};
use tokio_util::sync::CancellationToken;

const DRAFT_1: &str = "the version to review";
const APPROVE: &str = r#"{"decision":"approve"}"#;
const REJECT: &str = r#"{"decision":"reject"}"#;
const RETURN: &str = r#"{"decision":"return","note":"tighten the summary"}"#;

fn gated(draft: Arc<dyn LlmProvider>) -> RunPlan {
    plan(vec![
        step("draft", draft),
        StepPlan {
            hand_off: HandOff::Gate { max_returns: 2 },
            ..step("approve", never())
        },
        step("publish", never()),
    ])
}

/// A run on the rig's store, waiting at its gate.
async fn waiting(rig: &Rig) -> RunOutcome {
    let outcome = run_plan(
        rig.store.as_ref().expect("a project"),
        owner(),
        "manual",
        &gated(texts(&[DRAFT_1])),
        CancellationToken::new(),
    )
    .await
    .unwrap();
    assert_eq!(outcome.status, "waiting_human", "{outcome:?}");
    outcome
}

fn db(rig: &Rig) -> PathBuf {
    rig.runtime.as_ref().unwrap().state_db()
}

/// The data of an `inbox.updated` event has exactly two keys, `id` and
/// `status`, and reads as `am_api::InboxUpdatedDto`.
fn assert_id_and_status_only(e: &EventDto) {
    let keys: BTreeSet<&str> = e
        .data
        .as_object()
        .unwrap_or_else(|| panic!("an object: {e:?}"))
        .keys()
        .map(String::as_str)
        .collect();
    assert_eq!(keys, BTreeSet::from(["id", "status"]), "{e:?}");
    let dto: InboxUpdatedDto = serde_json::from_value(e.data.clone()).unwrap();
    assert_eq!(serde_json::to_value(&dto).unwrap(), e.data);
}

/// R1 (matrix row 13, D13): an item closed by the owner's stop is refused
/// over the API, in AD-14's envelope (409 `run-cancelled`), for approve,
/// reject and return, and nothing is written; `GET` shows the close; the
/// item's events carry its id and status only.
#[tokio::test]
async fn a_closed_item_is_refused_over_the_api_with_run_cancelled() {
    let rig = with_project_writer().await;
    // The run watcher publishes `inbox.updated` (as rule_15_inbox's row
    // 39; manager-approved fix, 2026-12-02: the red run never started it).
    let _watch = am_server::watch_runs(&rig.state, Duration::from_millis(50));
    let s = rig.sign_in().await;
    let mut ws = rig.events_with_session(&s, Some(0)).await;
    tokio::time::sleep(Duration::from_millis(300)).await;
    let run = waiting(&rig).await;
    let item = run.item.clone().expect("the Review item");
    let mut seen = Vec::new();
    events_until(&mut ws, &mut seen, |e| {
        e.kind == EVENT_INBOX_UPDATED && e.data["id"] == item.as_str()
    })
    .await;

    rig.store
        .as_ref()
        .unwrap()
        .writer()
        .exec(
            owner(),
            WriteCommand::StopRun {
                run_id: run.run_id.clone(),
                calls: vec![],
                by: am_store::StopBy::Direct,
                nonce: None,
            },
        )
        .unwrap();
    let closed = journal(&db(&rig));
    assert_eq!(closed.runs[0].status, "cancelled");
    let row = closed.items.iter().find(|i| i.id == item).unwrap();
    assert_eq!(row.closed.as_deref(), Some("run_cancelled"));
    assert_eq!(row.decision, None, "a close decides nothing");

    for body in [APPROVE, REJECT, RETURN] {
        let r = resolve(&rig, &s, &item, body).await;
        assert_no_cors(&r);
        let e = envelope(&r, 409, "run-cancelled");
        assert!(
            !e.message.is_empty(),
            "refused in words ({body}): {}",
            r.text()
        );
        let now = journal(&db(&rig));
        assert_eq!(now.items, closed.items, "{body}: nothing is written");
        assert_eq!(now.steps, closed.steps, "{body}");
        assert_eq!(now.inputs, closed.inputs, "{body}");
        assert_eq!(now.audit, closed.audit, "{body}: no audit entry");
    }

    let r = rig.get(&item_path(&item), &s.auth()).await;
    assert_eq!(r.status, 200, "{}", r.text());
    assert!(
        r.body.contains("\"closed\":\"runCancelled\""),
        "camelCase close: {}",
        r.body
    );
    let one: InboxItemDetailDto = serde_json::from_str(&r.body).unwrap();
    assert_eq!(one.item.closed.as_deref(), Some("runCancelled"));
    assert_eq!(one.item.decision, None);

    seen.extend(ws.take(50, Duration::from_millis(700)).await);
    let events: Vec<&EventDto> = seen
        .iter()
        .filter(|e| e.kind == EVENT_INBOX_UPDATED && e.data["id"] == item.as_str())
        .collect();
    assert!(!events.is_empty(), "the item's events: {seen:#?}");
    for e in events {
        assert_id_and_status_only(e);
        let text = e.data.to_string();
        for words in [
            DRAFT_1,
            row.title.as_str(),
            row.body.as_str(),
            "run_cancelled",
        ] {
            assert!(!text.contains(words), "an event holds no text: {text}");
        }
    }
}
