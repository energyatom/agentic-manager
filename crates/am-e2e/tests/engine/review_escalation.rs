//! Epic 4 story 26 at the engine (AD-42 *Escalation to a person*, amended
//! 2026-12-09; AD-8, AD-10, AD-15, AD-28, AD-29, AD-36, AD-43): when an AI
//! reviewer's return would pass the gate's `max_returns`, the gate does not
//! fail. The run waits at one Review item for a person on the held
//! delivery; the person's approve releases the hand-off (what they saw
//! becomes current), their reject fails it with a Failure item, and their
//! return runs the step again with their note as a trusted input, not
//! counted, and sends the next draft to the person with no AI review.
//! Only a judgement of return escalates: a provider failure or a timeout
//! still fails the gate.
//!
//! The ticket's FakeLlm replay of the all-9B case (verify (8)) is the
//! first test: the reviewer returns three times for a fault in its input
//! (a fact the producer received, which the author could not change), the
//! run escalates, a person approves and the run completes.
//!
//! Generic ids only (AD-23). FakeLlm only. Written before the escalation
//! exists (2026-12-09).
#![forbid(unsafe_code)]

#[path = "support/mod.rs"]
mod support;

#[path = "support/handoff.rs"]
mod handoff;

#[path = "support/fanout.rs"]
mod fanout;

#[path = "support/review.rs"]
mod review;

#[path = "support/lineage.rs"]
mod rig;

use std::sync::Arc;
use std::time::Duration;

use am_domain::{Decision, HumanActor, InboxKind, LlmProvider, Part, REVIEWER_HAT};
use am_engine::run::{ReviewPlan, RunOutcome, RunPlan, continue_run};
use am_store::{InboxItemRow, Reader, Store};
use am_testkit::{FakeLlm, ScriptedTurn};
use handoff::*;
use review::*;
use rig::lineage;
use support::*;
use tokio_util::sync::CancellationToken;

const WAITING_REVIEW: &str = "waiting_review";
/// The receiving step of the producer's document version.
const RECEIVER: &str = "take";
/// What the step before the producer hands it: a fact the reviewer
/// disputes, which the author cannot fix by rewriting.
const INPUT_FACT: &str = "The earlier step counted 12 entries. canary-input-fact";
/// The reviewer's three returns, each about the input, not the author's work.
const ABOUT_THE_INPUT: [&str; 3] = [
    "The input says 12 entries; that count looks wrong. canary-ai-note-1",
    "The input's count of 12 is still unverified. canary-ai-note-2",
    "The input's count is wrong; return until it is fixed. canary-ai-note-3",
];
/// The person's return note.
const PERSON_NOTE: &str = "Say once that the count comes from the earlier step. canary-person-note";

fn person() -> HumanActor {
    HumanActor::new("owner", REVIEWER_HAT)
}

fn resolve(store: &Store, item: &str, decision: Decision, note: Option<&str>) {
    store
        .writer()
        .resolve_inbox_item(person(), item, decision, note.map(str::to_string))
        .unwrap_or_else(|e| panic!("{decision:?} on {item}: {e}"));
}

async fn go_on(store: &Store, run: &str, plan: &RunPlan) -> RunOutcome {
    continue_run(store, run, plan, CancellationToken::new())
        .await
        .unwrap_or_else(|e| panic!("continue {run}: {e}"))
}

/// The open Review items on attempts of `key`.
fn review_items(j: &Journal, key: &str) -> Vec<InboxItemRow> {
    let ids: Vec<String> = j.attempts(key).into_iter().map(|s| s.id).collect();
    j.items
        .iter()
        .filter(|i| {
            i.kind == InboxKind::Review && i.step_run_id.as_ref().is_some_and(|s| ids.contains(s))
        })
        .cloned()
        .collect()
}

/// [`BEFORE`] says its fact (the producer's `next` input); [`PRODUCER`] versions
/// [`DOCUMENT`] and hands the version into [`RECEIVER`] (team
/// [`OTHER_TEAM`]) under `review`.
fn document_flow(
    before: Arc<dyn LlmProvider>,
    producer: Arc<dyn LlmProvider>,
    receiver: Arc<dyn LlmProvider>,
    review: ReviewPlan,
) -> RunPlan {
    with_review(
        plan(vec![
            step(BEFORE, before),
            documenting(step(PRODUCER, producer), DOCUMENT),
            received(step(RECEIVER, receiver)),
        ]),
        into_step(PRODUCER, RECEIVER, &[OTHER_TEAM], document_payload()),
        review,
    )
}

fn the_three_returns() -> Arc<FakeLlm> {
    says_in_turn(
        &ABOUT_THE_INPUT
            .iter()
            .map(|n| returned(n))
            .chain([approve()])
            .collect::<Vec<_>>(),
    )
}

/// Verify (1), (3), (5), (8): the all-9B case replayed. The reviewer
/// returns three times (`max_returns: 2`) for a fault in the producer's
/// input; the gate escalates to one tainted Review item on the third
/// draft's held version, with no Failure item; continuing the run before
/// the person answers calls no model. The person approves: the version
/// they were shown becomes current, the hand-off is delivered, the
/// receiver runs and the run succeeds. The journal keeps the AI's three
/// verdicts and the person's (Human) as separate rows, and lineage shows
/// both on the third draft.
#[tokio::test]
async fn the_all_9b_case_escalates_and_a_persons_approve_completes_the_run() {
    let p = project();
    let checker = the_three_returns();
    let producer = drafts();
    let receiver = texts(&[TAKEN]);
    let plan = document_flow(
        texts(&[INPUT_FACT]),
        producer.clone(),
        receiver.clone(),
        ai_review(PRODUCER, checker.clone(), 2, None),
    );

    let waiting = drive(&p.store, &plan).await;

    assert_eq!(waiting.status, "waiting_human", "{waiting:?}");
    let j = journal(&p.db);
    assert!(failures(&j).is_empty(), "no Failure item: {:#?}", j.items);
    assert_eq!(j.attempt(PRODUCER, 3).status, WAITING_REVIEW);
    let items = review_items(&j, PRODUCER);
    assert_eq!(items.len(), 1, "{:#?}", j.items);
    let item = items[0].clone();
    assert_eq!(
        item.step_run_id.as_deref(),
        Some(&j.attempt(PRODUCER, 3).id[..])
    );
    assert_eq!(item.status, "open");
    assert!(item.taint.is_tainted());
    assert_eq!(waiting.item.as_deref(), Some(item.id.as_str()));
    assert_eq!(
        versions(&p.db)
            .iter()
            .map(|v| v.review.as_str())
            .collect::<Vec<_>>(),
        ["returned", "returned", "awaiting_review"]
    );
    assert_eq!(checker.calls(), 3);
    assert!(never_started(&j, RECEIVER));

    // Nothing moves until a person answers.
    let again = go_on(&p.store, &waiting.run_id, &plan).await;
    assert_eq!(again.status, "waiting_human");
    assert_eq!(again.item.as_deref(), Some(item.id.as_str()));
    assert_eq!((checker.calls(), producer.calls()), (3, 3));

    resolve(&p.store, &item.id, Decision::Approve, None);
    let out = go_on(&p.store, &waiting.run_id, &plan).await;

    assert_eq!(out.status, "succeeded", "{out:?}");
    assert_eq!(checker.calls(), 3, "no AI review after the escalation");
    assert_eq!(receiver.calls(), 1);
    let v = versions(&p.db);
    assert_eq!(v[2].review, "approved");
    let reader = Reader::open(&p.db).unwrap();
    assert_eq!(reader.latest_document_version(DOCUMENT).unwrap(), Some(3));
    let verdicts = verdicts(&p.db, &out.run_id);
    let shape: Vec<(String, i64, bool)> = verdicts
        .iter()
        .map(|v| (v.verdict.clone(), v.return_no, v.item_id.is_some()))
        .collect();
    assert_eq!(
        shape,
        [
            ("return".to_string(), 1, false),
            ("return".to_string(), 2, false),
            ("return".to_string(), 3, false),
            ("approve".to_string(), 0, true),
        ]
    );
    assert_eq!(verdicts[3].actor.describe(), "You (Reviewer)");
    assert_eq!(
        verdicts[3].producer_step_run_id,
        verdicts[2].producer_step_run_id
    );
    assert_eq!(verdicts[3].version_id.as_deref(), Some(v[2].id.as_str()));
    let l = lineage(&p.db, &v[2].id);
    let third = l
        .nodes
        .iter()
        .find(|n| n.step_key == PRODUCER && n.attempt == 3)
        .expect("the third draft's node");
    assert_eq!(
        third
            .verdicts
            .iter()
            .map(|v| (
                v.verdict.as_str(),
                v.review_step.is_some(),
                v.item.is_some()
            ))
            .collect::<Vec<_>>(),
        [("return", true, false), ("approve", false, true)]
    );
    assert_eq!(third.verdicts.len(), 2, "{:#?}", third.verdicts);
    assert_eq!(third.verdicts[1].actor, "You (Reviewer)");
}

/// Verify (3): the person returns the escalated item. The producer runs
/// again with the person's note as a trusted input (never fenced), no AI
/// note of that return; the return is not counted against `max_returns`
/// (no Failure item); the next draft goes to a Review item for the person
/// with no AI review of it; the person's approve then moves the work on
/// to the gate.
#[tokio::test]
async fn a_persons_return_runs_the_step_again_and_its_next_draft_goes_to_the_person() {
    let p = project();
    let producer = drafts();
    let checker = says_in_turn(&[
        returned(ABOUT_THE_INPUT[0]),
        returned(ABOUT_THE_INPUT[1]),
        approve(),
    ]);
    let plan = ai_flow(producer.clone(), checker.clone(), 1);
    let waiting = drive(&p.store, &plan).await;
    assert_eq!(waiting.status, "waiting_human", "{waiting:?}");
    let first = waiting.item.clone().expect("the escalation item");

    resolve(&p.store, &first, Decision::Return, Some(PERSON_NOTE));
    let again = go_on(&p.store, &waiting.run_id, &plan).await;

    assert_eq!(again.status, "waiting_human", "{again:?}");
    let j = journal(&p.db);
    assert!(failures(&j).is_empty(), "not counted: {:#?}", j.items);
    let tries = j.attempts(PRODUCER);
    assert_eq!(
        tries.iter().map(|s| s.status.as_str()).collect::<Vec<_>>(),
        ["looped_back", "looped_back", WAITING_REVIEW]
    );
    let inputs = j.inputs_of(&tries[2].id);
    assert!(
        inputs.iter().any(|i| i.kind == "gate_note"),
        "the person's note: {inputs:#?}"
    );
    assert!(
        inputs.iter().all(|i| i.kind != "review_note"),
        "{inputs:#?}"
    );
    let request = producer.requests().pop().unwrap();
    let carried = carriers(&request, PERSON_NOTE);
    assert_eq!(carried.len(), 1, "{request:#?}");
    assert!(
        matches!(carried[0], Part::Trusted(_)),
        "a person's note is a trusted input: {:?}",
        carried[0]
    );
    assert!(carriers(&request, ABOUT_THE_INPUT[1]).is_empty());
    assert_eq!(reviews_of(&j, PRODUCER).len(), 2, "no AI review of draft 3");
    assert_eq!(checker.calls(), 2);
    let items = review_items(&j, PRODUCER);
    assert_eq!(items.len(), 2, "{:#?}", j.items);
    let second = items
        .iter()
        .find(|i| i.step_run_id.as_deref() == Some(&tries[2].id[..]))
        .expect("a Review item on draft 3");
    assert_eq!(second.status, "open");
    assert!(second.taint.is_tainted());
    assert_eq!(again.item.as_deref(), Some(second.id.as_str()));
    let v = verdicts(&p.db, &waiting.run_id);
    assert_eq!(
        v.iter()
            .map(|v| (v.verdict.as_str(), v.item_id.is_some()))
            .collect::<Vec<_>>(),
        [("return", false), ("return", false), ("return", true)]
    );

    resolve(&p.store, &second.id, Decision::Approve, None);
    let out = go_on(&p.store, &waiting.run_id, &plan).await;
    assert_eq!(out.status, "waiting_human", "{out:?}");
    let j = journal(&p.db);
    assert_eq!(j.attempt(PRODUCER, 3).status, "succeeded");
    assert_eq!(j.attempt(GATE, 1).status, "waiting_human");
    assert_eq!(checker.calls(), 2);
}

/// Verify (3): the person's reject of the escalated item fails the hand-off
/// with one Failure item, as any reject does.
#[tokio::test]
async fn a_persons_reject_of_the_escalated_item_fails_the_run_with_one_failure_item() {
    let p = project();
    let checker = says_in_turn(&[returned(ABOUT_THE_INPUT[0])]);
    let plan = ai_flow(drafts(), checker.clone(), 0);
    let waiting = drive(&p.store, &plan).await;
    let item = waiting.item.clone().expect("the escalation item");

    resolve(&p.store, &item, Decision::Reject, Some("Not usable."));
    let applied =
        am_engine::gate::apply_resolution(&p.store.writer(), &Reader::open(&p.db).unwrap(), &item)
            .unwrap();

    assert!(applied.run_failed, "{applied:?}");
    let j = journal(&p.db);
    assert_eq!(j.runs[0].status, "failed");
    assert_eq!(failures(&j).len(), 1, "{:#?}", j.items);
    assert_eq!(
        delivery_from(&p.db, &waiting.run_id, PRODUCER)
            .review
            .as_deref(),
        Some("rejected")
    );
}

/// Verify (4): only a judgement of return escalates. At the limit, a
/// provider failure of the next review still fails the gate with one
/// Failure item, and no Review item is raised.
#[tokio::test]
async fn a_provider_failure_at_the_limit_still_fails_the_gate() {
    let p = project();
    let checker = Arc::new(FakeLlm::new(vec![
        ScriptedTurn::text(returned(ABOUT_THE_INPUT[0])),
        fanout::failing_turn(),
    ]));
    let plan = ai_flow(drafts(), checker.clone(), 1);

    let out = drive(&p.store, &plan).await;

    assert_eq!(out.status, "failed", "{out:?}");
    let j = journal(&p.db);
    assert_eq!(failures(&j).len(), 1, "{:#?}", j.items);
    assert!(review_items(&j, PRODUCER).is_empty(), "{:#?}", j.items);
    let v = verdicts(&p.db, &out.run_id);
    assert_eq!(v.last().unwrap().verdict, "failed");
}

/// Verify (4): at the limit, a review's timeout still fails the gate.
#[tokio::test(start_paused = true)]
async fn a_timeout_at_the_limit_still_fails_the_gate() {
    let p = project();
    let checker = Arc::new(FakeLlm::new(vec![
        ScriptedTurn::text(returned(ABOUT_THE_INPUT[0])),
        ScriptedTurn::hang(),
    ]));
    let review = ai_review(PRODUCER, checker, 1, Some(Duration::from_secs(60)));
    let plan = gated_flow(drafts(), review);

    let out = drive(&p.store, &plan).await;

    assert_eq!(out.status, "failed", "{out:?}");
    let j = journal(&p.db);
    assert_eq!(failures(&j).len(), 1, "{:#?}", j.items);
    assert!(review_items(&j, PRODUCER).is_empty());
    assert_eq!(
        verdicts(&p.db, &out.run_id).last().unwrap().verdict,
        "timed_out"
    );
}

// ------------------------------------------------------------ review round 1

const TEN_MINUTES: Duration = Duration::from_secs(600);

fn writer_clock(at: jiff::Timestamp) {
    am_store::testing::set_writer_clock(Some(Box::new(move || at)));
}

fn after(minutes: i64) -> jiff::Timestamp {
    CLOCK
        .parse::<jiff::Timestamp>()
        .unwrap()
        .checked_add(jiff::SignedDuration::from_mins(minutes))
        .unwrap()
}

/// Review round 1, item 1 (manager default, 2026-12-09; the AD is
/// silent): the AI review's `timeout` (10 minutes) bounds only the AI's
/// own review. The escalated item has no due time: past 10 minutes and a
/// day later the drive still waits at it, `expire_overdue` expires
/// nothing, and the person's approve is taken and moves the run on, with
/// no `timed_out` verdict. Written before the fix.
#[tokio::test]
async fn the_ai_reviews_timeout_never_bounds_the_persons_escalated_item() {
    writer_clock(after(0));
    let p = project();
    let clock = am_testkit::FakeClock::at(CLOCK);
    let checker = says_in_turn(&[
        returned(ABOUT_THE_INPUT[0]),
        returned(ABOUT_THE_INPUT[1]),
        returned(ABOUT_THE_INPUT[2]),
    ]);
    let plan = RunPlan {
        clock: clock.clone(),
        ..gated_flow(drafts(), ai_review(PRODUCER, checker, 2, Some(TEN_MINUTES)))
    };
    let waiting = drive(&p.store, &plan).await;
    assert_eq!(waiting.status, "waiting_human", "{waiting:?}");
    let item = waiting.item.clone().expect("the escalation item");

    for minutes in [11, 24 * 60 + 1] {
        clock.set(&am_store::ts(after(minutes)));
        writer_clock(after(minutes));
        let again = go_on(&p.store, &waiting.run_id, &plan).await;
        assert_eq!(again.status, "waiting_human", "{minutes} min: {again:?}");
        assert_eq!(again.item.as_deref(), Some(item.as_str()));
        let expired =
            am_engine::review::expire_overdue(&p.store, &am_store::ts(after(minutes))).unwrap();
        assert!(expired.is_empty(), "{minutes} min: {expired:?}");
    }
    resolve(&p.store, &item, Decision::Approve, None);
    let out = go_on(&p.store, &waiting.run_id, &plan).await;

    assert_eq!(out.status, "waiting_human", "at the gate: {out:?}");
    let j = journal(&p.db);
    assert_eq!(j.attempt(PRODUCER, 3).status, "succeeded");
    assert_eq!(j.attempt(GATE, 1).status, "waiting_human");
    assert!(failures(&j).is_empty(), "{:#?}", j.items);
    let v = verdicts(&p.db, &waiting.run_id);
    assert!(v.iter().all(|v| v.verdict != "timed_out"), "{v:#?}");
}

/// Review round 1, item 1, the reverse: a plain person reviewer's item
/// with the same 10-minute timeout still expires past it.
#[tokio::test]
async fn a_plain_person_items_timeout_still_expires_it() {
    writer_clock(after(0));
    let p = project();
    let clock = am_testkit::FakeClock::at(CLOCK);
    let plan = RunPlan {
        clock: clock.clone(),
        ..gated_flow(drafts(), person_review(PRODUCER, 2, Some(TEN_MINUTES)))
    };
    let waiting = drive(&p.store, &plan).await;
    assert_eq!(waiting.status, "waiting_human", "{waiting:?}");

    clock.set(&am_store::ts(after(11)));
    writer_clock(after(11));
    let out = go_on(&p.store, &waiting.run_id, &plan).await;

    assert_eq!(out.status, "failed", "{out:?}");
    let v = verdicts(&p.db, &waiting.run_id);
    assert_eq!(v.last().unwrap().verdict, "timed_out");
}
