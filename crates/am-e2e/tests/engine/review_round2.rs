//! Epic 3 story 16a, review round 2 (tester, 2026-12-03): failing tests for
//! the round 2 items at the engine (AD-8, AD-9, AD-36, AD-40, AD-42; owner
//! answer Q1 (a)).
//!
//! - item 3 (money): a reviewed fan-in whose fan-in Question a person
//!   answered `continue_with_finished`; the AI reviewer's return naming the
//!   dropped branch is `unclear` with code `branch` (a counted return),
//!   never a store error; every review call settled once, none sent again.
//!   The reviewer is offered no branch keys after the person's answer, and
//!   only the branches the join counted otherwise.
//! - item 4 (money): a reviewer reply longer than `JOURNAL_ENTRY_LIMIT` is
//!   `unclear` with code `size`, no store error, nothing sent again, and
//!   the journaled output is never the full reply.
//! - item 5a: the reviewer's instruction lists a reviewed fan-in's branch
//!   keys (config ids only), and none for a producer that is no fan-in.
//! - item 5b: after a person rejects a hand-off Review item, the applied
//!   outcome names the Failure item (`Applied.item`, `RunOutcome.item`).
//! - item 5c is not reachable from outside: `hand_off_input` builds every
//!   fenced part as text (output, document version, rows; `row_inputs`
//!   too), so no realistic input yields a non-text fenced payload part.
//!
//! Generic ids only (AD-23). FakeLlm only; no network.
#![forbid(unsafe_code)]

#[path = "support/mod.rs"]
mod support;

#[path = "support/handoff.rs"]
mod handoff;

#[path = "support/fanout.rs"]
mod fanout;

#[path = "support/review.rs"]
mod review;

use std::path::Path;
use std::sync::Arc;

use am_domain::{
    ChatRequest, Decision, HumanActor, InboxKind, LlmProvider, QuestionChoice, REVIEWER_HAT,
};
use am_engine::run::{BranchFailure, JoinWait, RunOutcome, RunPlan, continue_run, run_plan};
use am_store::{HandOffPayload, JOURNAL_ENTRY_LIMIT, Reader};
use am_testkit::FakeLlm;
use handoff::*;
use review::*;
use support::*;
use tokio_util::sync::CancellationToken;

fn person() -> HumanActor {
    HumanActor::new("owner", REVIEWER_HAT)
}

/// The run of `first`, the fan-out over the three seats on `models`, the
/// fan-in `gather` joined by `join`, reviewed by [`CHECKER`] on `checker`
/// and handing its output into a person's gate.
fn reviewed_fan_in(
    models: [Arc<dyn LlmProvider>; 3],
    join: am_engine::run::JoinPlan,
    checker: Arc<dyn LlmProvider>,
    max_returns: u32,
) -> RunPlan {
    let mut base = fanout::three(models, join, fanout::answers(fanout::GATHERED));
    base.steps.push(received(gate(GATE, never())));
    with_review(
        base,
        into_step(fanout::FAN_IN, GATE, &[OTHER_TEAM], HandOffPayload::Output),
        ai_review(fanout::FAN_IN, checker, max_returns, None),
    )
}

/// Everything a request carries, as text (system and every message part).
fn request_text(request: &ChatRequest) -> String {
    format!("{request:?}")
}

/// The branch keys of [`fanout::SEATS`] a request's instructions name
/// (its system parts and its instruction parts, where a branch-key line
/// stands). Story 4.22 (superseded expectation): the fan-in's branch
/// outputs are now shown to the reviewer, fenced as `input:branch:<seat>`,
/// so the seats' names appear in fenced data too; a key is offered only by
/// an instruction.
fn keys_named(request: &ChatRequest) -> Vec<&'static str> {
    let mut text: String = request.system.iter().map(|i| i.text()).collect();
    for m in &request.messages {
        for p in &m.parts {
            if let am_domain::Part::Instruction(i) = p {
                text.push_str(i.text());
            }
        }
    }
    fanout::SEATS
        .iter()
        .copied()
        .filter(|k| text.contains(k))
        .collect()
}

/// Every review attempt's calls are settled, each once, and the model was
/// asked exactly as many times as the ledger holds calls (nothing sent
/// without a row, nothing sent again).
fn assert_calls_settled_once(db: &Path, run: &str, review_of: &str, model_calls: usize) {
    let j = journal(db);
    let mut ids = Vec::new();
    for review in reviews_of(&j, review_of) {
        for c in j.calls_of(&review.id) {
            assert!(c.settled, "settled: {c:#?}");
            assert_ne!(c.status, "lost", "{c:#?}");
            ids.push(c.id.clone());
        }
    }
    let unique: std::collections::BTreeSet<_> = ids.iter().collect();
    assert_eq!(unique.len(), ids.len(), "each call once: {ids:#?}");
    assert_eq!(
        ids.len(),
        model_calls,
        "the model was asked once per ledger row"
    );
    fanout::assert_nothing_open(db, run);
}

// ------------------------------------------------------------ item 3

/// Item 3 (money; D10, round 1 item 10): seat-two fails, the fan-in asks,
/// a person answers `continue_with_finished` (seat-two dropped); the AI
/// reviewer then returns naming seat-two, twice (the reply and its one
/// repair). The drive returns no error; the first verdict is `unclear`
/// with code `branch` (a counted return, no branch on the row, no branch
/// re-run); every review call is settled once and none is sent again.
/// The reviewer's request names no branch key after the person's answer.
#[tokio::test]
async fn a_return_naming_a_branch_the_person_dropped_is_unclear_and_settled_once() {
    let p = project();
    let two = Arc::new(FakeLlm::new(vec![fanout::failing_turn()]));
    let dropped = returned_branch("Check the second region again.", fanout::SEATS[1]);
    let checker = says_in_turn(&[dropped.clone(), dropped, approve()]);
    let plan = reviewed_fan_in(
        [
            fanout::answers(&fanout::says(fanout::SEATS[0])),
            two,
            fanout::answers(&fanout::says(fanout::SEATS[2])),
        ],
        fanout::join_of(&fanout::SEATS, JoinWait::All, 3, BranchFailure::Ask),
        checker.clone(),
        2,
    );

    let asked = drive(&p.store, &plan).await;
    assert_eq!(asked.status, "waiting_human", "{asked:?}");
    let j = journal(&p.db);
    let questions: Vec<_> = j
        .items
        .iter()
        .filter(|i| i.kind == InboxKind::Question && i.status == "open")
        .cloned()
        .collect();
    assert_eq!(questions.len(), 1, "{:#?}", j.items);
    fanout::answer(
        &p.store,
        &questions[0].id,
        QuestionChoice::ContinueWithFinished,
    );

    let out = continue_run(&p.store, &asked.run_id, &plan, CancellationToken::new())
        .await
        .unwrap_or_else(|e| panic!("the drive returns an outcome, never a store error: {e}"));

    let v = verdicts(&p.db, &out.run_id);
    assert!(!v.is_empty(), "{out:?}");
    assert_eq!(v[0].verdict, "unclear", "{v:#?}");
    assert_eq!(v[0].code.as_deref(), Some("branch"), "{v:#?}");
    assert_eq!(v[0].branch, None);
    assert_eq!(v[0].return_no, 1, "an unclear verdict counts as a return");
    let j = journal(&p.db);
    assert_eq!(
        fanout::branch_attempts(&j, fanout::SEATS[1]).len(),
        1,
        "the dropped branch never re-runs"
    );
    let first = &reviews_of(&j, fanout::FAN_IN)[0];
    assert_eq!(
        j.calls_of(&first.id).len(),
        2,
        "the reply and its one repair, nothing more"
    );
    assert_calls_settled_once(&p.db, &out.run_id, fanout::FAN_IN, checker.calls());
    let requests = checker.requests();
    assert!(!requests.is_empty());
    assert!(
        keys_named(&requests[0]).is_empty(),
        "no branch key offered after the person's answer: {:?}",
        keys_named(&requests[0])
    );
}

/// Item 3's other half (D10): with no person's answer, the reviewer's
/// request offers only the branch keys the join counted. Quorum 2 under
/// `continue`: seat-two fails, seat-one and seat-three are counted.
#[tokio::test]
async fn the_reviewer_is_offered_only_the_branch_keys_the_join_counted() {
    let p = project();
    let checker = says_in_turn(&[approve()]);
    let plan = reviewed_fan_in(
        [
            fanout::answers(&fanout::says(fanout::SEATS[0])),
            fanout::fails(),
            fanout::answers(&fanout::says(fanout::SEATS[2])),
        ],
        fanout::join_of(&fanout::SEATS, JoinWait::Quorum, 2, BranchFailure::Continue),
        checker.clone(),
        2,
    );

    let out = drive(&p.store, &plan).await;

    assert_eq!(out.status, "waiting_human", "{out:?}");
    let requests = checker.requests();
    assert_eq!(requests.len(), 1, "{out:?}");
    assert_eq!(
        keys_named(&requests[0]),
        vec![fanout::SEATS[0], fanout::SEATS[2]],
        "the counted branch keys only"
    );
}

// ------------------------------------------------------------ item 4

/// Item 4 (money; C4 `size`, round 1 item 15): the reviewer's reply (and
/// its repair) is longer than `JOURNAL_ENTRY_LIMIT`. The result is
/// `unclear` with code `size` (past `max_returns` 0: story 4.26, the gate
/// escalates to one Review item, no Failure item), no store error, both calls settled once and none
/// sent again; the review's journaled output is a hash or nothing, never
/// the full reply.
#[tokio::test]
async fn a_reply_over_the_journal_limit_is_unclear_size_and_never_journaled_whole() {
    let p = project();
    let huge = format!(
        "{{\"verdict\":\"approve\",\"note\":\"{}\"}}",
        "x".repeat(JOURNAL_ENTRY_LIMIT + 16)
    );
    let checker = says_in_turn(&[huge.clone(), huge.clone()]);
    let plan = ai_flow(texts(&[FIRST_DRAFT]), checker.clone(), 0);

    let out: RunOutcome = run_plan(&p.store, owner(), "manual", &plan, CancellationToken::new())
        .await
        .unwrap_or_else(|e| panic!("the drive returns an outcome, never a store error: {e}"));

    assert_eq!(out.status, "waiting_human", "{out:?}");
    assert!(out.item.is_some(), "the escalation's Review item: {out:?}");
    let v = verdicts(&p.db, &out.run_id);
    assert_eq!(v.len(), 1, "{v:#?}");
    assert_eq!(v[0].verdict, "unclear");
    assert_eq!(v[0].code.as_deref(), Some("size"));
    assert_eq!(checker.calls(), 2, "the reply and its one repair");
    assert_calls_settled_once(&p.db, &out.run_id, PRODUCER, checker.calls());
    let j = journal(&p.db);
    let review = &reviews_of(&j, PRODUCER)[0];
    match review.output.as_deref() {
        None => {}
        Some(o) => {
            assert!(
                o.len() == 64 && o.bytes().all(|b| b.is_ascii_hexdigit()),
                "a hash, never the reply: {} bytes",
                o.len()
            );
        }
    }
    let failures = failures(&j);
    assert!(failures.is_empty(), "{:#?}", j.items);
}

// ------------------------------------------------------------ item 5a

/// Item 5a (D10): a reviewed fan-in's reviewer is told the fan-out's
/// branch keys (config ids) in its instruction; a producer that is no
/// fan-in gets none. Checked on the request and on the journaled prompt.
#[tokio::test]
async fn the_reviewers_instruction_lists_a_fan_ins_branch_keys_only() {
    let p = project();
    let checker = says_in_turn(&[approve()]);
    let plan = reviewed_fan_in(
        [
            fanout::answers(&fanout::says(fanout::SEATS[0])),
            fanout::answers(&fanout::says(fanout::SEATS[1])),
            fanout::answers(&fanout::says(fanout::SEATS[2])),
        ],
        fanout::join_of(&fanout::SEATS, JoinWait::All, 3, BranchFailure::Fail),
        checker.clone(),
        2,
    );
    let out = drive(&p.store, &plan).await;
    assert_eq!(out.status, "waiting_human", "{out:?}");
    let requests = checker.requests();
    assert_eq!(requests.len(), 1);
    assert_eq!(keys_named(&requests[0]), fanout::SEATS.to_vec());
    let j = journal(&p.db);
    let review = &reviews_of(&j, fanout::FAN_IN)[0];
    let journaled: String = j
        .parts_of(&review.id)
        .into_iter()
        .filter(|part| part.call_seq == 0)
        .map(|part| format!("{part:?}"))
        .collect();
    for key in fanout::SEATS {
        assert!(journaled.contains(key), "journaled prompt names {key}");
    }

    // A producer that is no fan-in: no branch key anywhere in its request.
    let q = project();
    let plain = says_in_turn(&[approve()]);
    let out = drive(&q.store, &ai_flow(texts(&[FIRST_DRAFT]), plain.clone(), 2)).await;
    assert_eq!(out.status, "waiting_human", "{out:?}");
    let requests = plain.requests();
    assert_eq!(requests.len(), 1);
    assert!(keys_named(&requests[0]).is_empty());
    let text = request_text(&requests[0]);
    assert!(!text.contains("branch key"), "no branch line: {text}");
}

// ------------------------------------------------------------ item 5b

/// A project and the person-reviewed gated flow.
fn person_reviewed() -> (Project, RunPlan) {
    (
        project(),
        gated_flow(drafts(), person_review(PRODUCER, 2, None)),
    )
}

/// Item 5b: a person rejects the hand-off Review item; applying it names
/// the Failure item it raised (`Applied.item`), not the Review item.
#[tokio::test]
async fn applying_a_persons_reject_names_the_failure_item() {
    let (p, plan) = person_reviewed();
    let waiting = drive(&p.store, &plan).await;
    assert_eq!(waiting.status, "waiting_human", "{waiting:?}");
    let review_item = waiting.item.clone().expect("the Review item");
    p.store
        .writer()
        .resolve_inbox_item(
            person(),
            &review_item,
            Decision::Reject,
            Some("Not fit to hand on.".into()),
        )
        .unwrap();

    let reader = Reader::open(&p.db).unwrap();
    let applied = am_engine::gate::apply_resolution(&p.store.writer(), &reader, &review_item)
        .unwrap_or_else(|e| panic!("apply: {e}"));

    assert!(applied.run_failed, "{applied:?}");
    let j = journal(&p.db);
    let fails = failures(&j);
    assert_eq!(fails.len(), 1, "{:#?}", j.items);
    assert_eq!(
        applied.item.as_deref(),
        Some(fails[0].id.as_str()),
        "the applied outcome names the Failure item: {applied:?}"
    );
}

/// Item 5b through the drive: after the person's reject, the run's
/// outcome names the Failure item, never the Review item.
#[tokio::test]
async fn the_run_outcome_after_a_persons_reject_is_the_failure_item() {
    let (p, plan) = person_reviewed();
    let waiting = drive(&p.store, &plan).await;
    assert_eq!(waiting.status, "waiting_human", "{waiting:?}");
    let review_item = waiting.item.clone().expect("the Review item");
    p.store
        .writer()
        .resolve_inbox_item(
            person(),
            &review_item,
            Decision::Reject,
            Some("Not fit to hand on.".into()),
        )
        .unwrap();

    let out = continue_run(&p.store, &waiting.run_id, &plan, CancellationToken::new())
        .await
        .unwrap_or_else(|e| panic!("continue: {e}"));

    assert_eq!(out.status, "failed", "{out:?}");
    let j = journal(&p.db);
    let fails = failures(&j);
    assert_eq!(fails.len(), 1, "{:#?}", j.items);
    assert_eq!(
        out.item.as_deref(),
        Some(fails[0].id.as_str()),
        "the outcome names the Failure item: {out:?}"
    );
}
