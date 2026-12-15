//! Epic 3 story 16, review gates by a seat of another department, at the
//! engine (plan E1 to E15; AD-8, AD-9, AD-10, AD-16, AD-24, AD-27, AD-28,
//! AD-36, AD-40 to AD-42; owner answers Q1 (a), Q2 (a), Q3 (a), Q4 (a)).
//!
//! The plan's E1 to E7 run on a temporary copy of the reference sample with
//! `gate: review` added to its last step (D13, Q4). The sample becomes a
//! `RunPlan` only inside am-app's `agentic run` (its `plan_of`), so at the
//! engine level these tests build the equivalent generic plan in code
//! (`support/review.rs`: a producer of team `core` hands its output into a
//! person's `gate: review`, the hand-off reviewed by a seat of team
//! `side`); the sample copy itself is driven by am-app's `review_cli`
//! tests. Test names are generic (no sample id in `crates/`); each doc
//! comment names its plan row.
//!
//! FakeLlm only (one provider per seat). Written before the review gate
//! exists (tester, 2026-12-02): this target fails to compile until
//! `RunPlan.reviews`, `ReviewPlan`, `NewHandOff.review`, `NewReview`,
//! `DeliveryRow.review`, `VerdictRow`, `Reader::{verdicts_of_run,
//! returns_of_gate, review_step_of}`, `StepStatus::WaitingReview` and
//! `ScriptedTurn::refusal()` exist.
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
use std::time::{Duration, Instant};

use am_domain::{
    Actor, Decision, HumanActor, InboxKind, LlmProvider, Part, QuestionChoice, REVIEWER_HAT,
    StepStatus, Taint,
};
use am_engine::run::{BranchFailure, JoinWait, RunPlan, continue_run, run_plan};
use am_store::{HandOffPayload, PromptSlot, Reader, StopBy, Store, WriteCommand};
use am_testkit::{FakeLlm, ScriptedTurn};
use handoff::*;
use review::*;
use support::*;
use tokio_util::sync::CancellationToken;

const WAITING_REVIEW: &str = "waiting_review";

fn person() -> HumanActor {
    HumanActor::new("owner", REVIEWER_HAT)
}

fn resolve(store: &Store, item: &str, decision: Decision, note: Option<&str>) {
    store
        .writer()
        .resolve_inbox_item(person(), item, decision, note.map(str::to_string))
        .unwrap_or_else(|e| panic!("{decision:?} on {item}: {e}"));
}

async fn go_on(store: &Store, run: &str, plan: &RunPlan) -> am_engine::run::RunOutcome {
    continue_run(store, run, plan, CancellationToken::new())
        .await
        .unwrap_or_else(|e| panic!("continue {run}: {e}"))
}

/// A person's `agentic stop` of `run` through the store.
fn stop(db: &Path, run: &str) {
    Store::open(db)
        .unwrap()
        .writer()
        .exec(
            owner(),
            WriteCommand::StopRun {
                run_id: run.into(),
                calls: vec![],
                by: StopBy::Direct,
                nonce: None,
            },
        )
        .unwrap_or_else(|e| panic!("stop {run}: {e}"));
}

/// The open Review item of the gate step, raised only after the approve.
fn gate_item(j: &Journal) -> am_store::InboxItemRow {
    let gate = j.attempt(GATE, 1);
    let items: Vec<_> = j
        .items
        .iter()
        .filter(|i| i.kind == InboxKind::Review && i.step_run_id.as_deref() == Some(&gate.id[..]))
        .cloned()
        .collect();
    assert_eq!(items.len(), 1, "{:#?}", j.items);
    items[0].clone()
}

#[test]
fn waiting_review_is_a_step_status() {
    assert_eq!(StepStatus::WaitingReview.as_str(), WAITING_REVIEW);
    assert!(StepStatus::ALL.contains(&StepStatus::WaitingReview));
}

/// E1 (matrix 1, Q4 (a)): the producer succeeds; until the reviewer's
/// approve commits, its attempt is `waiting_review`, its one delivery is
/// held (`pending`, review `held`), no verdict exists and the person's
/// gate has not started. After the approve: the delivery is released, the
/// producer `succeeded`, one `approve` verdict, and the gate waits on its
/// own Review item, still open (an AI approve never answers a human gate).
#[tokio::test]
async fn the_reviewers_verdict_holds_the_persons_gate_until_it_commits() {
    let p = project();
    let producer = texts(&[FIRST_DRAFT]);
    let checker = Watch::new(&p.db, says_in_turn(&[approve()]));
    let plan = ai_flow(producer.clone(), checker.clone(), 2);

    let out = drive(&p.store, &plan).await;

    assert_eq!(out.status, "waiting_human", "{out:?}");
    let seen = checker.seen();
    assert_eq!(seen.len(), 1, "one review call");
    let at = &seen[0];
    let held = at.journal.attempt(PRODUCER, 1);
    assert_eq!(held.status, WAITING_REVIEW, "{:#?}", at.journal.shape());
    assert!(
        never_started(&at.journal, GATE),
        "{:#?}",
        at.journal.shape()
    );
    assert_eq!(at.deliveries.len(), 1, "{:#?}", at.deliveries);
    assert_eq!(at.deliveries[0].status, "pending");
    assert_eq!(at.deliveries[0].review.as_deref(), Some("held"));
    assert!(at.verdicts.is_empty(), "{:#?}", at.verdicts);
    assert_eq!(at.pending, 0, "a held delivery is never pending");

    let j = journal(&p.db);
    let made = j.attempt(PRODUCER, 1);
    assert_eq!(made.status, "succeeded");
    assert_eq!(j.attempts(PRODUCER).len(), 1);
    let review = reviews_of(&j, PRODUCER);
    assert_eq!(review.len(), 1, "{:#?}", j.shape());
    assert_eq!(review[0].status, "succeeded");
    assert_eq!(
        Reader::open(&p.db)
            .unwrap()
            .review_step_of(&made.id)
            .unwrap()
            .as_deref(),
        Some(review[0].id.as_str())
    );
    let d = delivery_from(&p.db, &out.run_id, PRODUCER);
    assert_eq!(d.review.as_deref(), Some("approved"));
    assert_eq!(d.status, "delivered", "{d:#?}");
    let v = verdicts(&p.db, &out.run_id);
    assert_eq!(v.len(), 1, "{v:#?}");
    assert_eq!(v[0].verdict, "approve");
    assert_eq!(v[0].delivery_id, d.id);
    assert_eq!(v[0].producer_step_run_id, made.id);
    assert_eq!(
        v[0].review_step_run_id.as_deref(),
        Some(review[0].id.as_str())
    );
    assert_eq!(v[0].item_id, None);
    let g = j.attempt(GATE, 1);
    assert_eq!(g.status, "waiting_human");
    assert!(
        g.started_at.as_deref().unwrap() >= v[0].created_at.as_str(),
        "the gate started after the verdict commit"
    );
    let item = gate_item(&j);
    assert_eq!(item.status, "open", "the AI approve left the gate open");
    assert_eq!(out.item.as_deref(), Some(item.id.as_str()));
    assert_eq!((producer.calls(), checker.calls()), (1, 1));
}

/// E2, first half (matrix 2): a return re-runs the producer with the note
/// as its `review-note:<step>@<attempt>` input; the returned delivery is
/// superseded, a new held delivery and a new review follow; the approve
/// then releases only the second.
#[tokio::test]
async fn a_scripted_return_reruns_the_producer_with_the_note() {
    let p = project();
    let note = "Name the source of every figure. canary-note-one";
    let producer = drafts();
    let checker = says_in_turn(&[returned(note), approve()]);
    let plan = ai_flow(producer.clone(), checker.clone(), 2);

    let out = drive(&p.store, &plan).await;

    assert_eq!(out.status, "waiting_human", "{out:?}");
    let j = journal(&p.db);
    let tries = j.attempts(PRODUCER);
    assert_eq!(tries.len(), 2, "{:#?}", j.shape());
    assert_eq!(tries[0].status, "looped_back");
    assert_eq!(tries[1].status, "succeeded");
    let notes: Vec<_> = j
        .inputs_of(&tries[1].id)
        .into_iter()
        .filter(|i| i.kind == "review_note")
        .collect();
    assert_eq!(notes.len(), 1, "{:#?}", j.inputs_of(&tries[1].id));
    assert_eq!(notes[0].label, note_label(PRODUCER, 1));
    let requests = producer.requests();
    assert_eq!(requests.len(), 2);
    assert!(carriers(&requests[0], note).is_empty());
    assert!(
        !carriers(&requests[1], note).is_empty(),
        "the note is in the prompt"
    );
    let ds = deliveries_from(&p.db, &out.run_id, PRODUCER);
    assert_eq!(ds.len(), 2, "{ds:#?}");
    assert_eq!(ds[0].status, "superseded");
    assert_eq!(ds[0].review.as_deref(), Some("returned"));
    assert_eq!(ds[1].review.as_deref(), Some("approved"));
    let v = verdicts(&p.db, &out.run_id);
    assert_eq!(
        v.iter().map(|v| v.verdict.as_str()).collect::<Vec<_>>(),
        ["return", "approve"]
    );
    assert_eq!(v[0].note.as_deref(), Some(note));
    assert_eq!(v[0].return_no, 1);
    assert_eq!(
        Reader::open(&p.db)
            .unwrap()
            .returns_of_gate(&out.run_id, PRODUCER)
            .unwrap(),
        1
    );
    assert_eq!(reviews_of(&j, PRODUCER).len(), 2);
    assert_eq!(checker.calls(), 2);
}

/// E2, second half (matrix 3; story 4.26, AD-42 *Escalation to a
/// person*): with `max_returns: 2` the third return does not fail the
/// gate: it escalates. The run waits at one Review item for a person on
/// the third attempt's held delivery; no Failure item, nothing reaches the
/// gate, and no further AI review is asked for.
#[tokio::test]
async fn returns_past_max_returns_escalate_to_one_review_item() {
    let p = project();
    let producer = drafts();
    let checker = says_in_turn(&[
        returned("again one"),
        returned("again two"),
        returned("again three"),
    ]);
    let plan = ai_flow(producer.clone(), checker.clone(), 2);

    let out = drive(&p.store, &plan).await;

    assert_eq!(out.status, "waiting_human", "{out:?}");
    let j = journal(&p.db);
    assert_eq!(j.runs[0].status, "running");
    assert_eq!(
        j.attempts(PRODUCER)
            .iter()
            .map(|s| s.status.as_str())
            .collect::<Vec<_>>(),
        ["looped_back", "looped_back", WAITING_REVIEW]
    );
    assert!(failures(&j).is_empty(), "no Failure item: {:#?}", j.items);
    let third = j.attempt(PRODUCER, 3);
    let items: Vec<_> = j
        .items
        .iter()
        .filter(|i| i.kind == InboxKind::Review && i.step_run_id.as_deref() == Some(&third.id[..]))
        .collect();
    assert_eq!(items.len(), 1, "{:#?}", j.items);
    assert_eq!(out.item.as_deref(), Some(items[0].id.as_str()));
    assert!(items[0].taint.is_tainted());
    let ds = deliveries_from(&p.db, &out.run_id, PRODUCER);
    assert_eq!(ds.len(), 3, "{ds:#?}");
    assert_eq!(ds[2].review.as_deref(), Some("held"));
    assert!(ds.iter().all(|d| d.status != "delivered"));
    let v = verdicts(&p.db, &out.run_id);
    assert_eq!(v.iter().map(|v| v.return_no).collect::<Vec<_>>(), [1, 2, 3]);
    assert!(never_started(&j, GATE));
    assert_eq!((producer.calls(), checker.calls()), (3, 3));
}

/// E3 (matrix 4): reject ends the hand-off: producer and run `failed`, one
/// Failure item naming the reviewer seat and its note, the delivery
/// `cancelled` (`rejected`), no further producer attempt, no gate.
#[tokio::test]
async fn reject_ends_the_hand_off_with_a_failure_item_naming_the_reviewer() {
    let p = project();
    let note = "Not fit to cross: canary-reject-note";
    let producer = drafts();
    let checker = says_in_turn(&[rejected(note)]);
    let plan = ai_flow(producer.clone(), checker.clone(), 2);

    let out = drive(&p.store, &plan).await;

    assert_eq!(out.status, "failed", "{out:?}");
    let j = journal(&p.db);
    assert_eq!(j.runs[0].status, "failed");
    assert_eq!(j.attempts(PRODUCER).len(), 1);
    assert_eq!(j.attempt(PRODUCER, 1).status, "failed");
    let f = failures(&j);
    assert_eq!(f.len(), 1, "{:#?}", j.items);
    let words = format!("{} {}", f[0].title, f[0].body.words());
    assert!(words.contains(CHECKER), "{words}");
    assert!(words.contains(note), "{words}");
    let d = delivery_from(&p.db, &out.run_id, PRODUCER);
    assert_eq!(d.status, "cancelled");
    assert_eq!(d.review.as_deref(), Some("rejected"));
    let v = verdicts(&p.db, &out.run_id);
    assert_eq!(v.len(), 1);
    assert_eq!(v[0].verdict, "reject");
    assert_eq!(v[0].note.as_deref(), Some(note));
    assert!(never_started(&j, GATE));
    assert_eq!((producer.calls(), checker.calls()), (1, 1));
}

/// One unclear reply per grammar group (Design Notes, C4), and the code its
/// verdict row records when the code is certain.
/// A case: its name, its reply, the code its verdict row records.
type UnclearCase = (&'static str, fn() -> ScriptedTurn, Option<&'static str>);

fn unclear_cases() -> Vec<UnclearCase> {
    vec![
        (
            "extra text",
            || ScriptedTurn::text(r#"Sure! {"verdict":"approve"}"#),
            Some("shape"),
        ),
        (
            "case variant",
            || ScriptedTurn::text(r#"{"verdict":"Approve"}"#),
            Some("verdict"),
        ),
        (
            "several verdicts",
            || ScriptedTurn::text(r#"{"verdict":"approve","verdict":"return"}"#),
            Some("keys"),
        ),
        // Story 4.24 (AD-36 amended 2026-12-07): exactly one fenced block
        // now reads as its object, so the fenced case is one the reader
        // refuses (a tag other than `json`).
        (
            "fenced approve",
            || ScriptedTurn::text("```JSON\n{\"verdict\":\"approve\"}\n```"),
            Some("shape"),
        ),
        (
            "padded token",
            || ScriptedTurn::text(r#"{"verdict":" approve"}"#),
            Some("verdict"),
        ),
        ("empty", || ScriptedTurn::text(""), None),
        (
            "oversize",
            || {
                ScriptedTurn::text(format!(
                    r#"{{"verdict":"approve","note":"{}"}}"#,
                    "x".repeat(9_000)
                ))
            },
            Some("size"),
        ),
        (
            "malformed",
            || ScriptedTurn::text(r#"{"verdict":"approve",}"#),
            Some("json"),
        ),
        (
            "return without a note",
            || ScriptedTurn::text(r#"{"verdict":"return"}"#),
            Some("note"),
        ),
        (
            "branch on a producer that is no fan-in",
            || ScriptedTurn::text(r#"{"verdict":"return","note":"n","branch":"seat-nine"}"#),
            Some("branch"),
        ),
        (
            "tool call beside an approve",
            || {
                ScriptedTurn::text(r#"{"verdict":"approve"}"#)
                    .tool_call("resolve_inbox_item", r#"{"decision":"approve"}"#)
            },
            Some("tool"),
        ),
        ("refusal", ScriptedTurn::refusal, Some("stop")),
    ]
}

/// E4 (matrix 5, Q1 (a)): for each grammar group, an unclear reply is
/// repaired once (two review calls); a second unclear reply counts as a
/// return with no note, never an approve: the delivery is superseded
/// (`unclear`), the producer runs again from its own instruction, and the
/// next review's approve releases only the new delivery.
#[tokio::test]
async fn an_unclear_verdict_is_repaired_once_then_counts_as_a_return() {
    for (case, bad, code) in unclear_cases() {
        let p = project();
        let producer = drafts();
        let checker = Arc::new(FakeLlm::new(vec![
            bad(),
            bad(),
            ScriptedTurn::text(approve()),
        ]));
        let plan = ai_flow(producer.clone(), checker.clone(), 1);

        let out = drive(&p.store, &plan).await;

        assert_eq!(out.status, "waiting_human", "{case}: {out:?}");
        assert_eq!(
            checker.calls(),
            3,
            "{case}: one repair, then the next review"
        );
        let j = journal(&p.db);
        let first = &reviews_of(&j, PRODUCER)[0];
        assert_eq!(j.calls_of(&first.id).len(), 2, "{case}: one repair");
        let v = verdicts(&p.db, &out.run_id);
        assert_eq!(v.len(), 2, "{case}: {v:#?}");
        assert_eq!(v[0].verdict, "unclear", "{case}");
        assert!(v[0].code.is_some(), "{case}");
        if let Some(code) = code {
            assert_eq!(v[0].code.as_deref(), Some(code), "{case}");
        }
        assert_eq!(v[0].note, None, "{case}: an unclear return carries no note");
        assert_eq!(v[1].verdict, "approve", "{case}");
        let ds = deliveries_from(&p.db, &out.run_id, PRODUCER);
        assert_eq!(ds[0].status, "superseded", "{case}");
        assert_eq!(ds[0].review.as_deref(), Some("unclear"), "{case}");
        let tries = j.attempts(PRODUCER);
        assert_eq!(tries.len(), 2, "{case}");
        assert_eq!(tries[0].status, "looped_back", "{case}");
        assert!(
            j.inputs_of(&tries[1].id)
                .iter()
                .all(|i| i.kind != "review_note"),
            "{case}: no note"
        );
        assert!(j.tool_calls_of(&first.id).is_empty(), "{case}: nothing ran");
    }
}

/// E4, past the limit (story 4.26): with `max_returns: 0` an unclear
/// reply after its repair escalates to a person's Review item; nothing is
/// approved and no Failure item is raised.
#[tokio::test]
async fn an_unclear_verdict_past_max_returns_escalates_and_never_approves() {
    let p = project();
    let checker = texts(&[r#"{"verdict":"APPROVE"}"#]);
    let plan = ai_flow(drafts(), checker.clone(), 0);

    let out = drive(&p.store, &plan).await;

    assert_eq!(out.status, "waiting_human", "{out:?}");
    assert_eq!(checker.calls(), 2);
    let j = journal(&p.db);
    assert!(failures(&j).is_empty(), "{:#?}", j.items);
    let d = delivery_from(&p.db, &out.run_id, PRODUCER);
    assert_eq!(d.review.as_deref(), Some("held"));
    let v = verdicts(&p.db, &out.run_id);
    assert_eq!(v.len(), 1);
    assert_eq!(v[0].verdict, "unclear");
    assert!(never_started(&j, GATE));
}

/// E5 (matrix 6, Q1 (a)): the reviewer's reply hangs past the review
/// `timeout`: the open call settles by AD-9's rule, the gate fails with
/// one Failure item, the delivery is `cancelled` (`timed_out`), the
/// verdict is `timed_out`, and nothing is approved or returned. Review
/// round 1, item 5e: the declared timeout (60 s) is far below the
/// reviewer seat's wall clock (600 s), and the gate fails at the declared
/// one (under paused time), its reason naming the review's timeout.
#[tokio::test(start_paused = true)]
async fn a_review_timeout_fails_the_gate_and_nothing_is_approved() {
    let p = project();
    let checker = Arc::new(FakeLlm::new(vec![ScriptedTurn::hang()]));
    let producer = drafts();
    let declared = Duration::from_secs(60);
    let review = ai_review(PRODUCER, checker.clone(), 2, Some(declared));
    let seat_clock = review.reviewer.as_ref().unwrap().limits.wall_clock;
    assert!(seat_clock >= declared * 5, "{seat_clock:?}");
    let plan = gated_flow(producer.clone(), review);

    let began = tokio::time::Instant::now();
    let out = drive(&p.store, &plan).await;
    let took = began.elapsed();

    assert_eq!(out.status, "failed", "{out:?}");
    assert!(
        took >= declared && took < declared + Duration::from_secs(5),
        "fails at the declared timeout ({declared:?}), not the seat's wall clock ({seat_clock:?}): {took:?}"
    );
    let reason = out.reason.clone().unwrap_or_default();
    assert!(
        reason.contains("timeout") && reason.contains(PRODUCER),
        "the reason names the review's timeout: {reason}"
    );
    let j = journal(&p.db);
    assert_eq!(failures(&j).len(), 1, "{:#?}", j.items);
    assert_eq!(j.attempts(PRODUCER).len(), 1, "a timeout is no return");
    let d = delivery_from(&p.db, &out.run_id, PRODUCER);
    assert_eq!(d.status, "cancelled");
    assert_eq!(d.review.as_deref(), Some("timed_out"));
    let v = verdicts(&p.db, &out.run_id);
    assert_eq!(v.len(), 1, "{v:#?}");
    assert_eq!(v[0].verdict, "timed_out");
    let review = &reviews_of(&j, PRODUCER)[0];
    assert!(j.calls_of(&review.id).iter().all(|c| c.settled));
    fanout::assert_nothing_open(&p.db, &out.run_id);
    assert!(never_started(&j, GATE));
    assert_eq!(producer.calls(), 1);
}

/// E5, infrastructure (Q1 (a)): the reviewer's provider fails after its
/// chain (a non-transient error, no fallback): the gate fails with one
/// Failure item; it is no return (the producer is not re-run).
#[tokio::test]
async fn an_infrastructure_failure_of_the_reviewer_fails_the_gate() {
    let p = project();
    let producer = drafts();
    let plan = ai_flow(producer.clone(), fanout::fails(), 2);

    let out = drive(&p.store, &plan).await;

    assert_eq!(out.status, "failed", "{out:?}");
    let j = journal(&p.db);
    assert_eq!(failures(&j).len(), 1, "{:#?}", j.items);
    assert_eq!(j.attempts(PRODUCER).len(), 1);
    assert_eq!(producer.calls(), 1);
    let d = delivery_from(&p.db, &out.run_id, PRODUCER);
    assert_eq!(d.status, "cancelled");
    assert_eq!(d.review.as_deref(), Some("failed"));
    let v = verdicts(&p.db, &out.run_id);
    assert_eq!(v.len(), 1);
    assert_eq!(v[0].verdict, "failed");
    assert!(v[0].code.is_some());
    assert!(never_started(&j, GATE));
}

/// E6 (matrix 8): with a person as reviewer the producer waits
/// `waiting_review` on one Review item (no review step, no model call);
/// the person's approve through `resolve_inbox_item(HumanActor, ..)`
/// releases the delivery; the verdict's actor is the person, "You
/// (Reviewer)", and the gate then waits on its own item.
#[tokio::test]
async fn a_person_reviewer_gets_a_review_item_that_the_inbox_resolves_as_you_reviewer() {
    let p = project();
    let producer = drafts();
    let plan = gated_flow(producer.clone(), person_review(PRODUCER, 2, None));

    let waiting = drive(&p.store, &plan).await;

    assert_eq!(waiting.status, "waiting_human", "{waiting:?}");
    let j = journal(&p.db);
    let made = j.attempt(PRODUCER, 1);
    assert_eq!(made.status, WAITING_REVIEW);
    assert!(reviews_of(&j, PRODUCER).is_empty(), "no review step");
    let items: Vec<_> = j
        .items
        .iter()
        .filter(|i| i.kind == InboxKind::Review)
        .cloned()
        .collect();
    assert_eq!(items.len(), 1, "{:#?}", j.items);
    assert_eq!(items[0].step_run_id.as_deref(), Some(&made.id[..]));
    assert_eq!(items[0].max_returns, Some(2));
    assert_eq!(waiting.item.as_deref(), Some(items[0].id.as_str()));
    assert!(never_started(&j, GATE));
    assert_eq!(
        delivery_from(&p.db, &waiting.run_id, PRODUCER)
            .review
            .as_deref(),
        Some("held")
    );

    resolve(&p.store, &items[0].id, Decision::Approve, None);
    let out = go_on(&p.store, &waiting.run_id, &plan).await;

    assert_eq!(out.status, "waiting_human", "{out:?}");
    let j = journal(&p.db);
    assert_eq!(j.attempt(PRODUCER, 1).status, "succeeded");
    assert_eq!(gate_item(&j).status, "open");
    let d = delivery_from(&p.db, &out.run_id, PRODUCER);
    assert_eq!(d.review.as_deref(), Some("approved"));
    let v = verdicts(&p.db, &out.run_id);
    assert_eq!(v.len(), 1, "{v:#?}");
    assert_eq!(v[0].verdict, "approve");
    assert_eq!(v[0].item_id.as_deref(), Some(items[0].id.as_str()));
    assert_eq!(v[0].review_step_run_id, None);
    assert_eq!(v[0].actor.describe(), "You (Reviewer)");
    let resolved = j.entries("inbox.resolved");
    assert_eq!(resolved.len(), 1);
    assert_eq!(resolved[0]["actor"]["kind"], "human");
    assert_eq!(resolved[0]["actor"]["hat"], "Reviewer");
    assert_eq!(producer.calls(), 1);
}

/// E6, return (matrix 8): the person's return re-runs the producer with
/// 3.4's `gate_note` input and counts on the same `max_returns` counter.
#[tokio::test]
async fn a_person_reviewers_return_reruns_the_producer_on_the_same_counter() {
    let p = project();
    let producer = drafts();
    let plan = gated_flow(producer.clone(), person_review(PRODUCER, 2, None));
    let waiting = drive(&p.store, &plan).await;
    let item = waiting.item.clone().expect("a Review item");

    resolve(&p.store, &item, Decision::Return, Some("Shorter, please."));
    let again = go_on(&p.store, &waiting.run_id, &plan).await;

    assert_eq!(again.status, "waiting_human", "{again:?}");
    let j = journal(&p.db);
    let tries = j.attempts(PRODUCER);
    assert_eq!(tries.len(), 2, "{:#?}", j.shape());
    assert_eq!(tries[0].status, "looped_back");
    assert_eq!(tries[1].status, WAITING_REVIEW);
    assert!(
        j.inputs_of(&tries[1].id)
            .iter()
            .any(|i| i.kind == "gate_note"),
        "{:#?}",
        j.inputs_of(&tries[1].id)
    );
    assert_eq!(
        Reader::open(&p.db)
            .unwrap()
            .returns_of_gate(&waiting.run_id, PRODUCER)
            .unwrap(),
        1
    );
    let v = verdicts(&p.db, &waiting.run_id);
    assert_eq!(v.len(), 1);
    assert_eq!(v[0].verdict, "return");
    assert_eq!(v[0].actor.describe(), "You (Reviewer)");
    let ds = deliveries_from(&p.db, &waiting.run_id, PRODUCER);
    assert_eq!(ds[0].status, "superseded");
    assert_eq!(ds[1].review.as_deref(), Some("held"));
}

/// E7 (AD-24): the AI verdict's audit entry names the reviewer seat, the
/// run and the review step; the verdict row's actor is the store-read
/// `Seat(<reviewer>, <run>, <step>.review)`.
#[tokio::test]
async fn the_ai_verdicts_audit_entry_names_seat_run_and_step() {
    let p = project();
    let plan = ai_flow(drafts(), says_in_turn(&[approve()]), 2);

    let out = drive(&p.store, &plan).await;

    let j = journal(&p.db);
    let entries = j.entries("review.verdict");
    assert_eq!(entries.len(), 1, "{:#?}", j.actions());
    let e = entries[0].to_string();
    assert!(e.contains(CHECKER), "{e}");
    assert!(e.contains(&out.run_id), "{e}");
    assert!(e.contains(&review_key(PRODUCER)), "{e}");
    assert!(!e.contains(FIRST_DRAFT), "no payload in the audit: {e}");
    let v = verdicts(&p.db, &out.run_id);
    match &v[0].actor {
        Actor::Seat { seat, run, step } => {
            assert_eq!(seat, CHECKER);
            assert_eq!(run.to_string(), out.run_id);
            assert_eq!(step.as_str(), review_key(PRODUCER).as_str());
        }
        other => panic!("a seat's verdict: {other:?}"),
    }
    assert_eq!(j.entries("review.started").len(), 1);
}

/// E8 (D4, D6): the reviewer's journaled prompt holds only its instruction
/// parts and exactly one payload part (the held delivery's label): no
/// loop-back, branch or note part; its request offers no tool and carries
/// the payload once. Story 4.22 (AD-42 as amended 2026-12-05, superseded
/// expectation): the producer's own `step:` input is now shown after the
/// payload, fenced as `input:step:…` with no text journaled, and nothing
/// else of its lineage.
#[tokio::test]
async fn the_ai_reviewers_journal_prompt_holds_only_its_instructions_and_the_payload() {
    let p = project();
    let checker = says_in_turn(&[approve()]);
    let plan = with_review(
        plan(vec![
            step(
                BEFORE,
                texts(&["Lineage the reviewer never sees: canary-lineage."]),
            ),
            step(PRODUCER, texts(&[FIRST_DRAFT])),
            received(gate(GATE, never())),
        ]),
        into_step(PRODUCER, GATE, &[OTHER_TEAM], HandOffPayload::Output),
        ai_review(PRODUCER, checker.clone(), 2, None),
    );

    let out = drive(&p.store, &plan).await;

    assert_eq!(out.status, "waiting_human", "{out:?}");
    let j = journal(&p.db);
    let made = j.attempt(PRODUCER, 1);
    assert!(
        j.labels_of(&made.id).iter().any(|l| l.starts_with("step:")),
        "the producer has lineage"
    );
    let review = &reviews_of(&j, PRODUCER)[0];
    let d = delivery_from(&p.db, &out.run_id, PRODUCER);
    let parts: Vec<_> = j
        .parts_of(&review.id)
        .into_iter()
        .filter(|p| p.call_seq == 0)
        .collect();
    let payload: Vec<_> = parts
        .iter()
        .filter(|p| matches!(p.slot, PromptSlot::Trusted | PromptSlot::Untrusted))
        .collect();
    assert_eq!(payload.len(), 2, "{parts:#?}");
    assert_eq!(payload[0].label, d.label);
    assert_eq!(payload[1].label, format!("input:step:{BEFORE}@1"));
    assert_eq!(payload[1].kind, am_store::PromptKind::Untrusted);
    assert_eq!(payload[1].text, None, "no shown text journaled");
    for part in &parts {
        assert!(
            matches!(
                part.slot,
                PromptSlot::Role
                    | PromptSlot::Goal
                    | PromptSlot::Backstory
                    | PromptSlot::Skill
                    | PromptSlot::Guidance
                    | PromptSlot::Memory
                    // Story 4.23 (AD-27 *Today line*): the engine's date line.
                    | PromptSlot::Today
                    | PromptSlot::Step
                    | PromptSlot::Trusted
                    | PromptSlot::Untrusted
            ),
            "{part:#?}"
        );
        for no in [
            "step:",
            "loop-back:",
            "branch:",
            "review-note:",
            "gate-note",
        ] {
            assert!(!part.label.starts_with(no), "{part:#?}");
        }
    }
    let inputs = j.inputs_of(&review.id);
    assert_eq!(inputs.len(), 1, "{inputs:#?}");
    assert_eq!(inputs[0].kind, "handoff");
    let requests = checker.requests();
    assert_eq!(requests.len(), 1);
    assert!(requests[0].tools.is_empty(), "no tool offered");
    assert!(offered(&requests[0]).is_empty());
    let lineage = carriers(&requests[0], "canary-lineage");
    assert_eq!(lineage.len(), 1, "{lineage:#?}");
    assert!(
        matches!(&lineage[0], Part::Untrusted(u) if u.label() == format!("input:step:{BEFORE}@1")),
        "only inside its input fence: {lineage:#?}"
    );
    assert_eq!(carriers(&requests[0], "canary-draft-one").len(), 1);
    let user: Vec<Part> = user_parts(&requests[0])
        .into_iter()
        .filter(|p| matches!(p, Part::Trusted(_) | Part::Untrusted(_)))
        .collect();
    assert_eq!(user.len(), 2, "{user:#?}");
}

/// A run of `first`, the fan-out `spread` over the three seats on
/// `models`, the fan-in `gather` (reviewed by [`CHECKER`] on `checker`)
/// handing its output into the person's gate.
fn reviewed_fan_in(
    models: [Arc<dyn LlmProvider>; 3],
    policy: BranchFailure,
    checker: Arc<dyn LlmProvider>,
    max_returns: u32,
) -> RunPlan {
    let mut base = fanout::three(
        models,
        fanout::join_of(&fanout::SEATS, JoinWait::All, 3, policy),
        fanout::answers(fanout::GATHERED),
    );
    base.steps.push(received(gate(GATE, never())));
    with_review(
        base,
        into_step(fanout::FAN_IN, GATE, &[OTHER_TEAM], HandOffPayload::Output),
        ai_review(fanout::FAN_IN, checker, max_returns, None),
    )
}

fn branch_models() -> [Arc<dyn LlmProvider>; 3] {
    [
        fanout::answers(&fanout::says(fanout::SEATS[0])),
        fanout::answers(&fanout::says(fanout::SEATS[1])),
        fanout::answers(&fanout::says(fanout::SEATS[2])),
    ]
}

/// E9 (matrix 10, D10): a return naming a branch that is not one of the
/// fan-out's pinned keys is unclear: repaired once, then a return of the
/// fan-in alone (no branch re-runs), never an approve.
#[tokio::test]
async fn a_verdict_naming_an_unknown_branch_is_unclear() {
    let p = project();
    let unknown = returned_branch("redo it", "seat-nine");
    let checker = says_in_turn(&[unknown.clone(), unknown, approve()]);
    let plan = reviewed_fan_in(branch_models(), BranchFailure::Fail, checker.clone(), 1);

    let out = drive(&p.store, &plan).await;

    assert_eq!(out.status, "waiting_human", "{out:?}");
    assert_eq!(checker.calls(), 3);
    let v = verdicts(&p.db, &out.run_id);
    assert_eq!(v[0].verdict, "unclear");
    assert_eq!(v[0].code.as_deref(), Some("branch"));
    assert_eq!(v[0].branch, None);
    let j = journal(&p.db);
    for seat in fanout::SEATS {
        assert_eq!(fanout::branch_attempts(&j, seat).len(), 1, "{seat}");
    }
    assert_eq!(j.attempts(fanout::FAN_IN).len(), 2, "{:#?}", j.shape());
}

/// E10 (matrix 9, D10, AD-36): a return naming a real branch re-runs only
/// that branch, then the fan-in, then a new review; 3.14's one Retry is
/// still offered when that branch then fails, and answering it lets the
/// run go on to the approve.
#[tokio::test]
async fn a_branch_return_reruns_only_that_branch_then_the_fan_in_and_keeps_the_retry() {
    let p = project();
    let two = Arc::new(FakeLlm::new(vec![
        ScriptedTurn::text(fanout::says(fanout::SEATS[1])),
        fanout::failing_turn(),
        ScriptedTurn::text(fanout::says(fanout::SEATS[1])),
    ]));
    let one = fanout::answers(&fanout::says(fanout::SEATS[0]));
    let three = fanout::answers(&fanout::says(fanout::SEATS[2]));
    let checker = says_in_turn(&[
        returned_branch("Check the second region again.", fanout::SEATS[1]),
        approve(),
    ]);
    let plan = reviewed_fan_in(
        [one.clone(), two.clone(), three.clone()],
        BranchFailure::Ask,
        checker.clone(),
        2,
    );

    let waiting = drive(&p.store, &plan).await;

    assert_eq!(waiting.status, "waiting_human", "{waiting:?}");
    let j = journal(&p.db);
    let v = verdicts(&p.db, &waiting.run_id);
    assert_eq!(v.len(), 1, "{v:#?}");
    assert_eq!(v[0].verdict, "return");
    assert_eq!(v[0].branch.as_deref(), Some(fanout::SEATS[1]));
    assert_eq!(fanout::branch_attempts(&j, fanout::SEATS[0]).len(), 1);
    assert_eq!(fanout::branch_attempts(&j, fanout::SEATS[2]).len(), 1);
    assert_eq!(fanout::branch_attempts(&j, fanout::SEATS[1]).len(), 2);
    let questions: Vec<_> = j
        .items
        .iter()
        .filter(|i| i.kind == InboxKind::Question)
        .cloned()
        .collect();
    assert_eq!(questions.len(), 1, "{:#?}", j.items);
    assert_eq!(
        questions[0].choices,
        fanout::fan_in_choices(),
        "the Retry is still offered"
    );

    fanout::answer(&p.store, &questions[0].id, QuestionChoice::RetryBranches);
    let out = go_on(&p.store, &waiting.run_id, &plan).await;

    assert_eq!(out.status, "waiting_human", "{out:?}");
    let j = journal(&p.db);
    assert_eq!(fanout::branch_attempts(&j, fanout::SEATS[0]).len(), 1);
    assert_eq!(fanout::branch_attempts(&j, fanout::SEATS[2]).len(), 1);
    assert_eq!(fanout::branch_attempts(&j, fanout::SEATS[1]).len(), 3);
    assert_eq!((one.calls(), two.calls(), three.calls()), (1, 3, 1));
    let v = verdicts(&p.db, &out.run_id);
    assert_eq!(
        v.iter().map(|v| v.verdict.as_str()).collect::<Vec<_>>(),
        ["return", "approve"]
    );
    assert_eq!(gate_item(&j).status, "open");
}

/// E11 (matrix 16, 3.15's re-run rule): a reviewed into-workflow hand-off
/// queues no receiving run while held (and none for the returned
/// attempt); after the approve exactly one, carrying the approved
/// attempt's payload.
#[tokio::test]
async fn a_reviewed_workflow_hand_off_starts_no_receiving_run_until_approve_and_one_after() {
    let p = project();
    let checker = Watch::new(&p.db, says_in_turn(&[returned("again"), approve()]));
    let plan = with_review(
        plan(vec![step(SENDER, texts(&[FIRST_DRAFT, SECOND_DRAFT]))]),
        into_workflow(SENDER, HandOffPayload::Output),
        ai_review(SENDER, checker.clone(), 2, None),
    );

    let out = drive(&p.store, &plan).await;

    assert_eq!(out.status, "succeeded", "{out:?}");
    for (n, at) in checker.seen().iter().enumerate() {
        assert!(
            at.journal.runs.iter().all(|r| r.workflow != RECV_WF),
            "call {n}: no receiving run while held"
        );
        assert_eq!(at.pending, 0, "call {n}");
    }
    assert_eq!(
        receiver_runs(&p.db).len(),
        1,
        "exactly one after the approve"
    );
    let ds = deliveries_from(&p.db, &out.run_id, SENDER);
    assert_eq!(ds.len(), 2, "{ds:#?}");
    assert_eq!(ds[0].status, "superseded");
    assert_eq!(ds[0].to_run, None, "the returned attempt started nothing");
    assert_eq!(ds[1].review.as_deref(), Some("approved"));
    assert!(deliver(&p.db).is_empty(), "nothing more to deliver");
    let take = texts(&[TAKEN]);
    let started = start_receiver(&p.store, &receiving(vec![step(TAKER, take.clone())]))
        .await
        .expect("the queued run starts");
    assert_eq!(started.status, "succeeded", "{started:?}");
    let sent = format!("{:?}", take.requests()[0]);
    assert!(sent.contains("canary-draft-two"), "{sent}");
    assert!(!sent.contains("canary-draft-one"), "{sent}");
    assert!(sent.contains(&label(SENDER, 2)), "{sent}");
}

/// E12 (Q2 (a), AD-9): each review call reserves before and settles after
/// its send on the sending run, each ledger row naming the reviewer's seat
/// and team; nothing stays reserved.
#[tokio::test]
async fn the_reviewers_calls_reserve_and_settle_on_the_run_with_the_reviewers_seat() {
    let p = project();
    let checker = texts(&[r#"{"verdict":"Approve"}"#, r#"{"verdict":"approve"}"#]);
    let plan = ai_flow(drafts(), checker.clone(), 2);

    let out = drive(&p.store, &plan).await;

    assert_eq!(out.status, "waiting_human", "{out:?}");
    let j = journal(&p.db);
    let review = &reviews_of(&j, PRODUCER)[0];
    let calls = j.calls_of(&review.id);
    assert_eq!(calls.len(), 2, "the reply and its repair: {calls:#?}");
    let rows: Vec<_> = j
        .ledger
        .iter()
        .filter(|l| l.step_run_id == review.id)
        .cloned()
        .collect();
    assert_eq!(rows.len(), calls.len(), "{rows:#?}");
    for c in &calls {
        assert!(c.settled, "{c:#?}");
        assert!(rows.iter().any(|l| l.model_call_id == c.id), "{c:#?}");
    }
    for l in &rows {
        assert_eq!(l.state, "settled", "{l:#?}");
        assert_eq!(l.seat.as_deref(), Some(CHECKER));
        assert_eq!(l.team.as_deref(), Some(OTHER_TEAM));
        assert_eq!(l.workflow, SEND_WF);
    }
    assert!(
        Reader::open(&p.db)
            .unwrap()
            .ledger_for_run(&out.run_id)
            .unwrap()
            .iter()
            .any(|l| l.step_run_id == review.id),
        "on the sending run"
    );
    fanout::assert_nothing_open(&p.db, &out.run_id);
}

/// The plan of E13, on fresh models (the checker's replies: an unclear
/// reply, then its repair's approve).
fn e13_plan() -> (RunPlan, Arc<FakeLlm>) {
    e13_resumed(0)
}

/// [`e13_plan`] for a resume after `settled` review calls settled: the
/// fresh checker plays only the replies not yet given (a settled reply is
/// rebuilt from the journal, never asked for again).
fn e13_resumed(settled: usize) -> (RunPlan, Arc<FakeLlm>) {
    let replies = [r#"{"verdict":"Approve"}"#, r#"{"verdict":"approve"}"#];
    let checker = texts(&replies[settled.min(1)..]);
    (ai_flow(drafts(), checker.clone(), 2), checker)
}

/// The review step's settled calls in the journal of `run`.
fn settled_review_calls(reader: &Reader, run: &str) -> Vec<am_store::CallRow> {
    let review: Vec<String> = reader
        .steps(run)
        .unwrap()
        .into_iter()
        .filter(|s| s.step_key == review_key(PRODUCER))
        .map(|s| s.id)
        .collect();
    reader
        .calls_for_run(run)
        .unwrap()
        .into_iter()
        .filter(|c| review.contains(&c.step_run_id) && c.settled)
        .collect()
}

/// E13 (matrix 15, AD-8): kill -9 right after the review's first call
/// settled, before its verdict: the resume rebuilds that reply, sends only
/// the repair, commits one verdict, and leaves the settled call's ledger
/// row as it was.
#[tokio::test]
async fn kill_after_the_review_call_settled_resumes_without_a_second_send() {
    let p = project();
    let (plan, first) = e13_plan();
    let run = kill_on(&p.db, &plan, |r: &Reader| {
        r.runs().unwrap().iter().any(|run| {
            settled_review_calls(r, &run.id).len() == 1
                && r.verdicts_of_run(&run.id).unwrap().is_empty()
        })
    })
    .await;
    assert_eq!(first.calls(), 1);
    let before = Reader::open(&p.db).unwrap().ledger_for_run(&run).unwrap();

    let (again, second) = e13_resumed(1);
    let out = resume(&p.db, &run, &again).await;

    assert_eq!(out.status, "waiting_human", "{out:?}");
    assert_eq!(second.calls(), 1, "only the repair is sent");
    let v = verdicts(&p.db, &run);
    assert_eq!(v.len(), 1, "{v:#?}");
    assert_eq!(v[0].verdict, "approve");
    let after = Reader::open(&p.db).unwrap().ledger_for_run(&run).unwrap();
    for row in &before {
        if row.state == "settled" {
            assert!(after.contains(row), "unchanged: {row:#?}");
        }
    }
    fanout::assert_nothing_open(&p.db, &run);
}

/// E13, every commit: a kill after each commit n of the whole run, then a
/// resume on fresh models. Whenever the review's calls had all settled at
/// the kill, the resume sends none of them again; every resume ends at
/// the gate with exactly one approve verdict and one approved delivery.
#[tokio::test]
async fn a_kill_at_every_commit_of_a_review_resumes_to_one_verdict() {
    let total = commits_of(&e13_plan().0).await;
    assert!(total > 3, "{total}");
    for n in 1..=total {
        let p = project();
        let Some(run) = kill_at(&p.db, &e13_plan().0, n).await else {
            continue;
        };
        let reader = Reader::open(&p.db).unwrap();
        let settled = settled_review_calls(&reader, &run).len();
        let ledger_before = reader.ledger_for_run(&run).unwrap();
        let (again, checker) = e13_resumed(settled);
        // A kill after the gate's own pause leaves a run that waits at the
        // gate's open item: nothing to resume, and the checks below hold.
        let interrupted = reader
            .interrupted_runs()
            .unwrap()
            .iter()
            .any(|r| r.id == run);

        if interrupted {
            let out = resume(&p.db, &run, &again).await;
            assert_eq!(out.status, "waiting_human", "commit {n}: {out:?}");
        }
        assert!(
            checker.calls() <= 2 - settled.min(2),
            "commit {n}: {settled} settled, {} sent again",
            checker.calls()
        );
        let v = verdicts(&p.db, &run);
        assert_eq!(v.len(), 1, "commit {n}: {v:#?}");
        assert_eq!(v[0].verdict, "approve", "commit {n}");
        let approved: Vec<_> = deliveries_from(&p.db, &run, PRODUCER)
            .into_iter()
            .filter(|d| d.review.as_deref() == Some("approved"))
            .collect();
        assert_eq!(approved.len(), 1, "commit {n}");
        let after = Reader::open(&p.db).unwrap().ledger_for_run(&run).unwrap();
        for row in ledger_before.iter().filter(|r| r.state == "settled") {
            assert!(after.contains(row), "commit {n}: {row:#?}");
        }
        fanout::assert_nothing_open(&p.db, &run);
    }
}

/// E14 (matrix 14, DR-247), AI reviewer: a stop while the review call is
/// open ends the producer and the review step `cancelled`, the run
/// `cancelled`, the open call settled by AD-9, the held delivery
/// `cancelled`; no verdict, no gate.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn stop_while_an_ai_review_waits_cancels_and_settles_by_ad_9() {
    let p = project();
    let marker = p.dir.path().join("review.hung");
    let checker = Arc::new(FakeLlm::new(vec![
        ScriptedTurn::text(approve()).hang_after(1, &marker),
    ]));
    let plan = ai_flow(drafts(), checker.clone(), 2);
    let token = CancellationToken::new();
    let stopper = {
        let token = token.clone();
        tokio::spawn(async move {
            let started = Instant::now();
            while !marker.exists() {
                assert!(started.elapsed() < Duration::from_secs(30), "never hung");
                tokio::time::sleep(Duration::from_millis(5)).await;
            }
            token.cancel();
        })
    };

    let out = run_plan(&p.store, owner(), "manual", &plan, token)
        .await
        .unwrap();
    stopper.await.unwrap();

    assert_eq!(out.status, "cancelled", "{out:?}");
    let j = journal(&p.db);
    assert_eq!(j.runs[0].status, "cancelled");
    assert_eq!(j.attempt(PRODUCER, 1).status, "cancelled");
    let review = &reviews_of(&j, PRODUCER)[0];
    assert_eq!(review.status, "cancelled");
    let d = delivery_from(&p.db, &out.run_id, PRODUCER);
    assert_eq!(d.status, "cancelled");
    assert_eq!(d.review.as_deref(), Some("cancelled"));
    assert!(verdicts(&p.db, &out.run_id).is_empty());
    fanout::assert_nothing_open(&p.db, &out.run_id);
    assert!(never_started(&j, GATE));
}

/// E14, person reviewer: a stop of the waiting run cancels the producer
/// and the held delivery and closes the Review item `run_cancelled`; it
/// can never be resolved afterwards.
#[tokio::test]
async fn stop_while_a_person_review_waits_closes_the_item_and_cancels_the_delivery() {
    let p = project();
    let plan = gated_flow(drafts(), person_review(PRODUCER, 2, None));
    let waiting = drive(&p.store, &plan).await;
    let item = waiting.item.clone().expect("a Review item");

    stop(&p.db, &waiting.run_id);

    let j = journal(&p.db);
    assert_eq!(j.runs[0].status, "cancelled");
    assert_eq!(j.attempt(PRODUCER, 1).status, "cancelled");
    let closed = j.items.iter().find(|i| i.id == item).unwrap();
    assert_eq!(closed.closed.as_deref(), Some("run_cancelled"));
    let d = delivery_from(&p.db, &waiting.run_id, PRODUCER);
    assert_eq!(d.status, "cancelled");
    assert!(
        p.store
            .writer()
            .resolve_inbox_item(person(), &item, Decision::Approve, None)
            .is_err(),
        "a closed item is never resolved"
    );
    assert!(verdicts(&p.db, &waiting.run_id).is_empty());
    fanout::assert_nothing_open(&p.db, &waiting.run_id);
}

/// E15 (C2, AD-16): the reviewer is pinned when the run starts. A run
/// waiting on a person's review goes on under a plan edited to a seat
/// reviewer: the person's approve still decides, no review step runs, the
/// seat's model is never called, and the verdict is the person's.
#[tokio::test]
async fn a_config_edit_during_the_wait_does_not_change_the_pinned_reviewer() {
    let p = project();
    let plan = gated_flow(drafts(), person_review(PRODUCER, 2, None));
    let waiting = drive(&p.store, &plan).await;
    let item = waiting.item.clone().expect("a Review item");
    let checker = says_in_turn(&[rejected("an edited reviewer must not run")]);
    let edited = gated_flow(drafts(), ai_review(PRODUCER, checker.clone(), 5, None));

    resolve(&p.store, &item, Decision::Approve, None);
    let out = go_on(&p.store, &waiting.run_id, &edited).await;

    assert_eq!(out.status, "waiting_human", "{out:?}");
    assert_eq!(checker.calls(), 0, "the pinned person decided");
    let j = journal(&p.db);
    assert!(reviews_of(&j, PRODUCER).is_empty());
    let v = verdicts(&p.db, &waiting.run_id);
    assert_eq!(v.len(), 1);
    assert_eq!(v[0].verdict, "approve");
    assert!(
        matches!(v[0].actor, Actor::Human { .. }),
        "{:?}",
        v[0].actor
    );
    assert_eq!(
        delivery_from(&p.db, &waiting.run_id, PRODUCER).taint,
        Taint::Clean
    );
}
