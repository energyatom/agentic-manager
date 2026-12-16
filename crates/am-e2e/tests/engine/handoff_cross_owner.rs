//! Epic 3 story 15, the owner's answers of 2026-12-02 (verbatim in the
//! plan), at the engine:
//!
//! - A (AD-29 as amended): only the hand-off input assembly reads a
//!   delivered version's text; it goes through unparsed, fenced, and taints
//!   the reader. A sender that saves Markdown A with `write_document` and
//!   then replies B delivers A: the receiver sees A only, under `@<v>`.
//! - B ("one receiving run per sending step, carrying the final successful
//!   attempt's version"): a loop-back, a gate Return and a fan-in Retry
//!   each leave one receiving run carrying the last attempt's payload; a
//!   re-run after that run started makes no second run and says so.
//!
//! FakeLlm only. Written before the fixes (manager, 2026-12-02).
#![forbid(unsafe_code)]

#[path = "support/mod.rs"]
mod support;

#[path = "support/handoff.rs"]
mod handoff;

#[path = "support/fanout.rs"]
mod fanout;

use std::sync::Arc;
use std::time::Duration;

use am_domain::{Decision, HumanActor, InboxKind, QuestionChoice, REVIEWER_HAT, Taint};
use am_engine::run::{BranchFailure, JoinWait, RunPlan, StepPlan, continue_run};
use am_store::{HandOffPayload, Reader, Store};
use handoff::*;
use serde_json::json;
use support::*;
use tokio_util::sync::CancellationToken;

const SAVED: &str = "# The saved version\n\nOnly this is the document. canary-saved-a";
const REPLIED: &str = "The final reply, not the document. canary-reply-b";

fn reviewer() -> HumanActor {
    HumanActor::new("owner", REVIEWER_HAT)
}

fn resolve(store: &Store, item: &str, decision: Decision, note: Option<&str>) {
    store
        .writer()
        .resolve_inbox_item(reviewer(), item, decision, note.map(str::to_string))
        .unwrap_or_else(|e| panic!("{decision:?} on {item}: {e}"));
}

/// The sender: it saves [`SAVED`] with `write_document`, then replies
/// [`REPLIED`]; the version is the saved Markdown, the output the reply.
fn saving_sender(db: &std::path::Path) -> StepPlan {
    let model = Live::new(
        db,
        vec![
            ask(vec![(
                "write_document",
                json!({ "document": DOCUMENT, "markdown": SAVED }),
            )]),
            say(REPLIED),
        ],
    );
    StepPlan {
        grants: ["write_document".to_string()].into_iter().collect(),
        ..documenting(step(SENDER, model), DOCUMENT)
    }
}

/// A: the receiver reads the version the sender saved, never its reply,
/// fenced under the delivery's `@<version>` label, and is tainted.
#[tokio::test]
async fn the_receiver_reads_the_saved_version_not_the_final_reply() {
    let p = project();
    let take = texts(&[TAKEN]);
    let plan = handing(
        plan(vec![
            saving_sender(&p.db),
            received(step(TAKER, take.clone())),
        ]),
        vec![into_step(SENDER, TAKER, &[OTHER_TEAM], document_payload())],
    );
    let out = drive(&p.store, &plan).await;
    assert_eq!(out.status, "succeeded", "{out:?}");
    let d = delivery_from(&p.db, &out.run_id, SENDER);
    assert_eq!(d.label, label(SENDER, 1), "version 1");
    let requests = take.requests();
    let parts = user_parts(&requests[0]);
    assert_eq!(fenced(&parts, &d.label), SAVED, "the version's own text");
    for r in &requests {
        assert!(carriers(r, "canary-reply-b").is_empty(), "never the reply");
    }
    let j = journal(&p.db);
    assert_eq!(
        j.attempt(TAKER, 1).taint,
        Taint::Tainted,
        "the reader is tainted"
    );
}

/// B, loop-back: the sending step runs twice (a later step loops back to
/// it); one receiving run, carrying the second attempt's output.
#[tokio::test]
async fn a_loop_back_leaves_one_receiving_run_with_the_last_attempts_payload() {
    let p = project();
    let send = step(SENDER, texts(&["the first try", "the second try"]));
    let check = looping(
        "check",
        texts(&[r#"{"reasons":["again"]}"#, r#"{"reasons":[]}"#]),
        SENDER,
        2,
    );
    let sending = sending_to_workflow(send, Some(check), HandOffPayload::Output);
    let out = drive(&p.store, &sending).await;
    assert_eq!(out.status, "succeeded", "{out:?}");
    assert_eq!(receiver_runs(&p.db).len(), 1, "one receiving run");
    let take = texts(&[TAKEN]);
    let started = start_receiver(&p.store, &receiving(vec![step(TAKER, take.clone())]))
        .await
        .expect("an outcome");
    assert_eq!(started.status, "succeeded", "{started:?}");
    let sent = format!("{:?}", take.requests()[0]);
    assert!(sent.contains("the second try"), "{sent}");
    assert!(!sent.contains("the first try"), "{sent}");
    assert!(sent.contains(&label(SENDER, 2)));
}

/// The sender, then a person's gate.
fn gated(send: StepPlan) -> RunPlan {
    sending_to_workflow(send, Some(gate("approve", never())), HandOffPayload::Output)
}

/// B, gate Return: the sender runs again after a person returns the gate;
/// one receiving run, carrying the second attempt's output.
#[tokio::test]
async fn a_gate_return_leaves_one_receiving_run_with_the_last_attempts_payload() {
    let p = project();
    let plan = gated(step(SENDER, texts(&["draft one", "draft two"])));
    let waiting = drive(&p.store, &plan).await;
    assert_eq!(waiting.status, "waiting_human", "{waiting:?}");
    resolve(
        &p.store,
        &waiting.item.clone().unwrap(),
        Decision::Return,
        Some("again"),
    );
    let again = continue_run(&p.store, &waiting.run_id, &plan, CancellationToken::new())
        .await
        .unwrap();
    assert_eq!(again.status, "waiting_human", "{again:?}");
    assert_eq!(receiver_runs(&p.db).len(), 1, "one receiving run");
    let take = texts(&[TAKEN]);
    let started = start_receiver(&p.store, &receiving(vec![step(TAKER, take.clone())]))
        .await
        .expect("an outcome");
    assert_eq!(started.status, "succeeded");
    let sent = format!("{:?}", take.requests()[0]);
    assert!(
        sent.contains("draft two") && !sent.contains("draft one"),
        "{sent}"
    );
}

/// B, after the start: the receiving run already started from the first
/// attempt; a gate Return re-runs the sender, which starts no second run:
/// its delivery is refused, with one Failure item on that attempt.
#[tokio::test]
async fn a_re_run_after_the_receiving_run_started_makes_no_second_run() {
    let p = project();
    let plan = gated(step(SENDER, texts(&["draft one", "draft two"])));
    let waiting = drive(&p.store, &plan).await;
    let take = texts(&[TAKEN]);
    start_receiver(&p.store, &receiving(vec![step(TAKER, take.clone())]))
        .await
        .expect("an outcome");
    resolve(
        &p.store,
        &waiting.item.clone().unwrap(),
        Decision::Return,
        Some("again"),
    );
    continue_run(&p.store, &waiting.run_id, &plan, CancellationToken::new())
        .await
        .unwrap();
    assert_eq!(receiver_runs(&p.db).len(), 1, "no second run");
    assert_eq!(take.calls(), 1);
    let j = journal(&p.db);
    let second = j.attempt(SENDER, 2);
    assert_eq!(second.status, "succeeded");
    let ds = deliveries(&p.db, &waiting.run_id);
    let mine: Vec<_> = ds.iter().filter(|d| d.from_step_run == second.id).collect();
    assert_eq!(mine.len(), 1);
    assert_eq!(mine[0].status, "refused");
    assert!(
        j.items
            .iter()
            .any(|i| i.kind == InboxKind::Failure
                && i.step_run_id.as_deref() == Some(&second.id[..])),
        "a Failure item says so"
    );
}

/// B, fan-in Retry: the fan-in sends; a branch fails, a person answers
/// Retry, the branch succeeds and the fan-in sends once: one receiving run.
#[tokio::test]
async fn a_fan_in_retry_leaves_one_receiving_run() {
    let p = project();
    let two = Arc::new(am_testkit::FakeLlm::new(vec![
        fanout::failing_turn(),
        am_testkit::ScriptedTurn::text(fanout::says(fanout::SEATS[1])),
    ]));
    let one = fanout::slow(&fanout::says(fanout::SEATS[0]), Duration::from_millis(50));
    let three = fanout::slow(&fanout::says(fanout::SEATS[2]), Duration::from_millis(50));
    let base = fanout::three(
        [one, two, three],
        fanout::join_of(&fanout::SEATS, JoinWait::All, 3, BranchFailure::Ask),
        texts(&["gathered"]),
    );
    let plan = RunPlan {
        hand_offs: vec![into_workflow(fanout::FAN_IN, HandOffPayload::Output)],
        ..base
    };
    let waiting = drive(&p.store, &plan).await;
    assert_eq!(waiting.status, "waiting_human", "{waiting:?}");
    fanout::answer(
        &p.store,
        &waiting.item.clone().unwrap(),
        QuestionChoice::RetryBranches,
    );
    let out = continue_run(&p.store, &waiting.run_id, &plan, CancellationToken::new())
        .await
        .unwrap();
    assert_eq!(out.status, "succeeded", "{out:?}");
    assert_eq!(receiver_runs(&p.db).len(), 1);
    let ds = deliveries(&p.db, &waiting.run_id);
    assert_eq!(ds.len(), 1, "{ds:#?}");
    let _ = Reader::open(&p.db).unwrap();
}

/// Review round 2, item 1: attempt 1 writes a row and hands it off into
/// the next step; a later step loops back, and attempt 2 succeeds writing
/// no row. The receiving step's next attempt reads nothing from attempt 1:
/// it fails before it starts, in words that say the hand-off was refused.
#[tokio::test]
async fn a_re_run_whose_payload_is_refused_leaves_the_receiver_nothing_to_read() {
    let p = project();
    let sender = Live::new(
        &p.db,
        vec![
            write(insert(json!({ "ref": "attempt-one" }))),
            say("done"),
            say("done again, no row"),
        ],
    );
    let take = texts(&[TAKEN]);
    let check = looping(
        "check",
        texts(&[r#"{"reasons":["again"]}"#, r#"{"reasons":[]}"#]),
        SENDER,
        2,
    );
    let plan = handing(
        plan(vec![
            writing(step(SENDER, sender)),
            received(step(TAKER, take.clone())),
            check,
        ]),
        vec![into_step(SENDER, TAKER, &[OTHER_TEAM], rows_payload())],
    );
    let out = drive(&p.store, &plan).await;
    assert_eq!(out.status, "failed", "{out:?}");
    assert_eq!(take.calls(), 1, "only the first attempt read a payload");
    let j = journal(&p.db);
    let second = j.attempt(TAKER, 2);
    assert!(second.started_at.is_none(), "never started");
    let words: Vec<String> = j
        .items
        .iter()
        .filter(|i| i.kind == InboxKind::Failure)
        .map(|i| format!("{} {}", i.title, i.body.words()))
        .collect();
    assert!(words.iter().any(|w| w.contains("refused")), "{words:#?}");
    let live: Vec<_> = deliveries(&p.db, &out.run_id)
        .into_iter()
        .filter(|d| matches!(d.status.as_str(), "pending" | "delivered"))
        .collect();
    assert!(live.is_empty(), "{live:#?}");
}
