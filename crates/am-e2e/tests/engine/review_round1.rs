//! Epic 3 story 16, review round 1 (tester, 2026-12-03): failing tests for
//! the triaged items at the engine (AD-8, AD-9, AD-28, AD-41, AD-42; owner
//! answers Q1 (a), Q3 (a)).
//!
//! - item 3: the drive's lazy expiry of a person's review reads the plan's
//!   clock (`RunPlan.clock`), never the writer's;
//! - item 4: `am_engine::review::expire_overdue` expires every overdue item
//!   it can, even when one before it cannot be expired;
//! - item 5c: an overdue Review item no one expired yet is not resolvable;
//! - item 5d and item 9: a reviewer whose request overflows its context
//!   window fails the gate with one Failure item whose verdict code is
//!   `overflow`; every review Failure item's payload is the producer's
//!   attempt (overflow and infrastructure failure alike, as a reject's);
//! - item 7: a reviewer that cannot read its payload (a document version
//!   over 1 MiB) fails the gate with a Failure item and verdict code
//!   `payload`; the drive returns an outcome, never a stuck error;
//! - item 11: a run whose reviewer's team does not accept the sending
//!   workflow is refused before `CreateRun`.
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
use std::time::Duration;

use am_domain::local::{ContextWindows, KnownWindow, WindowRead, WindowSource};
use am_domain::{BoxFuture, Decision, HumanActor, InboxKind, REVIEWER_HAT};
use am_engine::run::{RunError, RunOutcome, RunPlan, continue_run, run_plan};
use am_store::{HandOffPayload, Reader, Store};
use handoff::*;
use review::*;
use support::*;
use tokio_util::sync::CancellationToken;

/// The person review's timeout of these tests, and the times around it
/// (the plan's clock and the writer's both start at [`CLOCK`]).
const TIMEOUT: Duration = Duration::from_secs(60);
const PAST_DUE: &str = "2026-11-24T12:00:00Z";

fn person() -> HumanActor {
    HumanActor::new("owner", REVIEWER_HAT)
}

/// Sets this process's writer clock to `at` (one process per test under
/// nextest).
fn writer_clock(at: &'static str) {
    am_store::testing::set_writer_clock(Some(Box::new(move || at.parse().unwrap())));
}

async fn go_on(store: &Store, run: &str, plan: &RunPlan) -> RunOutcome {
    continue_run(store, run, plan, CancellationToken::new())
        .await
        .unwrap_or_else(|e| panic!("continue {run}: {e}"))
}

/// The person-reviewed gated flow with a [`TIMEOUT`], on a plan clock the
/// test holds.
fn timed_person_flow() -> (RunPlan, Arc<am_testkit::FakeClock>) {
    let clock = am_testkit::FakeClock::at(CLOCK);
    let plan = RunPlan {
        clock: clock.clone(),
        ..gated_flow(drafts(), person_review(PRODUCER, 2, Some(TIMEOUT)))
    };
    (plan, clock)
}

fn item_row(db: &Path, item: &str) -> am_store::InboxItemRow {
    Reader::open(db)
        .unwrap()
        .inbox_item(item)
        .unwrap()
        .unwrap_or_else(|| panic!("item {item}"))
}

// ------------------------------------------------------------ item 3

/// Item 3 (Q3): the plan's clock is past the person review's due time, the
/// writer's is not: the drive expires the item lazily (the gate fails with
/// a Failure item, the delivery `timed_out`, the run failed).
#[tokio::test]
async fn the_drive_expires_an_overdue_person_review_on_the_plans_clock() {
    writer_clock(CLOCK);
    let p = project();
    let (plan, clock) = timed_person_flow();
    let waiting = drive(&p.store, &plan).await;
    assert_eq!(waiting.status, "waiting_human", "{waiting:?}");
    let item = waiting.item.clone().expect("the Review item");

    clock.set(PAST_DUE);
    let out = go_on(&p.store, &waiting.run_id, &plan).await;

    assert_eq!(
        out.status, "failed",
        "the plan's clock is past due: {out:?}"
    );
    let row = item_row(&p.db, &item);
    assert_eq!(row.status, "open", "expired, never resolved");
    let j = journal(&p.db);
    assert_eq!(failures(&j).len(), 1, "{:#?}", j.items);
    let d = delivery_from(&p.db, &out.run_id, PRODUCER);
    assert_eq!(d.status, "cancelled");
    assert_eq!(d.review.as_deref(), Some("timed_out"));
    let v = verdicts(&p.db, &out.run_id);
    assert_eq!(v.len(), 1, "{v:#?}");
    assert_eq!(v[0].verdict, "timed_out");
    assert!(never_started(&j, GATE));
}

/// Item 3, the reverse: the writer's clock is past due, the plan's is not:
/// the drive does not expire the item; the run still waits on it.
#[tokio::test]
async fn the_drive_does_not_expire_on_the_writers_clock() {
    writer_clock(CLOCK);
    let p = project();
    let (plan, _clock) = timed_person_flow();
    let waiting = drive(&p.store, &plan).await;
    assert_eq!(waiting.status, "waiting_human", "{waiting:?}");
    let item = waiting.item.clone().expect("the Review item");

    writer_clock(PAST_DUE);
    let out = go_on(&p.store, &waiting.run_id, &plan).await;

    assert_eq!(
        out.status, "waiting_human",
        "the plan's clock is not past due: {out:?}"
    );
    assert_eq!(out.item.as_deref(), Some(item.as_str()));
    let j = journal(&p.db);
    assert!(failures(&j).is_empty(), "{:#?}", j.items);
    assert!(verdicts(&p.db, &out.run_id).is_empty());
    assert_eq!(
        delivery_from(&p.db, &out.run_id, PRODUCER)
            .review
            .as_deref(),
        Some("held")
    );
}

// ------------------------------------------------------------ item 4

/// Item 4 (Q3): two overdue person reviews in two runs; the first can no
/// longer be expired (its run has finished): `expire_overdue` logs it and
/// still expires the second, returning it.
#[tokio::test]
async fn expire_overdue_goes_on_past_an_item_it_cannot_expire() {
    writer_clock(CLOCK);
    let p = project();
    let (first_plan, _) = timed_person_flow();
    let first = drive(&p.store, &first_plan).await;
    assert_eq!(first.status, "waiting_human", "{first:?}");
    let (mut second_plan, _) = timed_person_flow();
    second_plan.workflow = "wf-two".into();
    second_plan.hand_offs[0].declared.to_workflow = "wf-two".into();
    let second = drive(&p.store, &second_plan).await;
    assert_eq!(second.status, "waiting_human", "{second:?}");
    let (a, b) = (first.item.clone().unwrap(), second.item.clone().unwrap());
    let overdue = Reader::open(&p.db)
        .unwrap()
        .overdue_reviews(PAST_DUE)
        .unwrap();
    let order: Vec<String> = overdue.iter().map(|o| o.item_id.clone()).collect();
    assert_eq!(
        order,
        vec![a.clone(), b.clone()],
        "the first is listed first"
    );
    // The first run finishes behind the engine's back: its item is still
    // listed as overdue, and its expiry is refused by the store.
    let conn = rusqlite::Connection::open(&p.db).unwrap();
    conn.execute(
        "UPDATE runs SET finished_at = ?2 WHERE id = ?1",
        rusqlite::params![first.run_id, "2026-11-24T10:00:30.000Z"],
    )
    .unwrap();
    drop(conn);

    let expired = am_engine::review::expire_overdue(&p.store, "2026-11-24T12:00:00.000Z")
        .unwrap_or_else(|e| panic!("the first item's refusal stopped the rest: {e}"));

    assert_eq!(expired, vec![b.clone()]);
    assert!(item_row(&p.db, &a).status == "open");
    let r = Reader::open(&p.db).unwrap();
    assert_eq!(r.run(&second.run_id).unwrap().unwrap().status, "failed");
    let failures: Vec<_> = r
        .inbox_items(&second.run_id)
        .unwrap()
        .into_iter()
        .filter(|i| i.kind == InboxKind::Failure)
        .collect();
    assert_eq!(failures.len(), 1, "{failures:#?}");
}

// ------------------------------------------------------------ item 5c

/// Item 5c (Q3): the writer's clock is past the item's due time and no one
/// expired it yet: a person's resolve is refused (an overdue item is never
/// resolved), and nothing about the gate moves.
#[tokio::test]
async fn an_overdue_review_item_is_not_resolvable_before_it_is_expired() {
    writer_clock(CLOCK);
    let p = project();
    let (plan, _) = timed_person_flow();
    let waiting = drive(&p.store, &plan).await;
    let item = waiting.item.clone().expect("the Review item");

    writer_clock(PAST_DUE);
    let resolved = p
        .store
        .writer()
        .resolve_inbox_item(person(), &item, Decision::Approve, None);

    assert!(resolved.is_err(), "an overdue item is not resolvable");
    let row = item_row(&p.db, &item);
    assert_eq!(row.status, "open");
    assert_eq!(row.decision, None);
    assert!(verdicts(&p.db, &waiting.run_id).is_empty());
    assert_eq!(
        delivery_from(&p.db, &waiting.run_id, PRODUCER)
            .review
            .as_deref(),
        Some("held")
    );
    // Before its due time the same resolve is taken.
    writer_clock("2026-11-24T10:00:30Z");
    p.store
        .writer()
        .resolve_inbox_item(person(), &item, Decision::Approve, None)
        .unwrap_or_else(|e| panic!("before its due time: {e}"));
}

// ------------------------------------------------------------ items 5d, 9

/// Windows by model: [`SMALL_MODEL`] is loaded at 4,096 tokens; every other
/// model is not checked.
struct ReviewerSmall;

const SMALL_MODEL: &str = "review-small";

impl ContextWindows for ReviewerSmall {
    fn window(&self, _account: String, model: String) -> BoxFuture<WindowRead> {
        Box::pin(async move {
            if model == SMALL_MODEL {
                WindowRead::Known(KnownWindow {
                    tokens: 4096,
                    source: WindowSource::Loaded,
                    warning: None,
                    thinks: false,
                })
            } else {
                WindowRead::NotChecked
            }
        })
    }
}

/// A producer's output of about 10,000 tokens.
fn big_draft() -> String {
    let mut text = String::from("The big draft:");
    while text.len() < 30_000 {
        text.push_str(" lorem ipsum");
    }
    text
}

/// Items 5d and 9 (Q1 (a)): the reviewer's request does not fit its
/// window: the gate fails with one Failure item that says the review
/// overflowed (never "a branch"), whose payload is the producer's attempt;
/// the verdict is `failed` with code `overflow`; no Question is raised; the
/// reviewer's model is never called; the producer is not re-run.
#[tokio::test]
async fn a_reviewer_context_overflow_fails_the_gate_with_an_overflow_failure() {
    let p = project();
    let big = big_draft();
    let producer = texts(&[big.as_str()]);
    let checker = says_in_turn(&[approve()]);
    let mut review = ai_review(PRODUCER, checker.clone(), 2, None);
    review.reviewer.as_mut().unwrap().model = SMALL_MODEL.into();
    let plan = RunPlan {
        windows: Some(Arc::new(ReviewerSmall) as Arc<dyn ContextWindows>),
        ..gated_flow(producer.clone(), review)
    };

    let out = drive(&p.store, &plan).await;

    assert_eq!(out.status, "failed", "{out:?}");
    assert_eq!(checker.calls(), 0, "an overflow sends nothing");
    assert_eq!(producer.calls(), 1, "an overflow is no return");
    let j = journal(&p.db);
    assert!(
        j.items.iter().all(|i| i.kind != InboxKind::Question),
        "a review never asks: {:#?}",
        j.items
    );
    let f = failures(&j);
    assert_eq!(f.len(), 1, "{:#?}", j.items);
    let made = j.attempt(PRODUCER, 1);
    assert_eq!(
        f[0].payload.as_deref(),
        Some(made.id.as_str()),
        "the Failure item names the producer's attempt"
    );
    assert_eq!(out.item.as_deref(), Some(f[0].id.as_str()));
    let words = format!("{}\n{}", f[0].title, f[0].body.words());
    assert!(words.contains("review"), "{words}");
    assert!(words.contains(PRODUCER), "{words}");
    assert!(words.contains("window"), "says it overflowed: {words}");
    assert!(!words.contains("branch"), "a review is no branch: {words}");
    let v = verdicts(&p.db, &out.run_id);
    assert_eq!(v.len(), 1, "{v:#?}");
    assert_eq!(v[0].verdict, "failed");
    assert_eq!(v[0].code.as_deref(), Some("overflow"), "{v:#?}");
    let d = delivery_from(&p.db, &out.run_id, PRODUCER);
    assert_eq!(d.status, "cancelled");
    assert_eq!(d.review.as_deref(), Some("failed"));
    assert!(never_started(&j, GATE));
}

/// Item 9: the Failure item of an infrastructure failure names the
/// producer's attempt, as a reject's does (one payload for every review
/// Failure item, whichever path made it).
#[tokio::test]
async fn every_review_failure_items_payload_is_the_producers_attempt() {
    // The reviewer's provider fails after its chain.
    let p = project();
    let out = drive(&p.store, &ai_flow(drafts(), fanout::fails(), 2)).await;
    assert_eq!(out.status, "failed", "{out:?}");
    let j = journal(&p.db);
    let f = failures(&j);
    assert_eq!(f.len(), 1, "{:#?}", j.items);
    let made = j.attempt(PRODUCER, 1);
    assert_eq!(
        f[0].payload.as_deref(),
        Some(made.id.as_str()),
        "infrastructure failure: the producer's attempt"
    );
    assert_eq!(v_code(&p.db, &out.run_id).as_deref(), Some("model"));

    // A reject (commit path): the same payload.
    let p = project();
    let out = drive(
        &p.store,
        &ai_flow(drafts(), says_in_turn(&[rejected("No.")]), 2),
    )
    .await;
    assert_eq!(out.status, "failed", "{out:?}");
    let j = journal(&p.db);
    let f = failures(&j);
    assert_eq!(f.len(), 1);
    assert_eq!(
        f[0].payload.as_deref(),
        Some(j.attempt(PRODUCER, 1).id.as_str())
    );
}

fn v_code(db: &Path, run: &str) -> Option<String> {
    let v = verdicts(db, run);
    assert_eq!(v.len(), 1, "{v:#?}");
    v[0].code.clone()
}

// ------------------------------------------------------------ item 7

/// The SQL of trigger `name`, as the database holds it.
fn trigger_sql(conn: &rusqlite::Connection, name: &str) -> String {
    conn.query_row(
        "SELECT sql FROM sqlite_master WHERE type = 'trigger' AND name = ?1",
        [name],
        |r| r.get(0),
    )
    .unwrap_or_else(|e| panic!("trigger {name}: {e}"))
}

/// Item 7 (D4, D5): the held delivery's document version is over 1 MiB
/// when the reviewer reads it (the journal changed behind the engine's
/// back after the hold): the review cannot read its payload, so the gate
/// fails with one Failure item and verdict code `payload`, the run
/// `failed`; the drive returns that outcome, not an error, and the
/// reviewer's model is never called.
#[tokio::test]
async fn a_reviewer_that_cannot_read_its_payload_fails_the_gate_with_code_payload() {
    let p = project();
    let checker = says_in_turn(&[approve()]);
    let plan = with_review(
        plan(vec![
            documenting(step(PRODUCER, drafts()), DOCUMENT),
            received(step(GATE, texts(&["taken"]))),
        ]),
        into_step(PRODUCER, GATE, &[OTHER_TEAM], document_payload()),
        ai_review(PRODUCER, checker.clone(), 2, None),
    );
    // Killed right after the hold, before the review step exists.
    let run = kill_on(&p.db, &plan, |r: &Reader| {
        r.runs().unwrap().iter().any(|run| {
            r.deliveries_of_run(&run.id).unwrap().iter().any(|d| {
                d.review.as_deref() == Some("held")
                    && r.review_step_of(&d.from_step_run).unwrap().is_none()
            })
        })
    })
    .await;
    let held = delivery_from(&p.db, &run, PRODUCER);
    assert_eq!(held.review.as_deref(), Some("held"));
    // The version's text (the producer's output) made over 1 MiB.
    let conn = rusqlite::Connection::open(&p.db).unwrap();
    let name = "step_runs_versioned_output_fixed";
    let sql = trigger_sql(&conn, name);
    conn.execute_batch(&format!("DROP TRIGGER {name};"))
        .unwrap();
    conn.execute(
        "UPDATE step_runs SET output = ?2 WHERE id = ?1",
        rusqlite::params![held.from_step_run, "x".repeat(1024 * 1024 + 1)],
    )
    .unwrap();
    conn.execute_batch(&sql).unwrap();
    drop(conn);

    let store = Store::open(&p.db).unwrap();
    let resumed =
        am_engine::resume::resume_run(&store, &run, &plan, CancellationToken::new(), owner()).await;

    let out = match resumed {
        Ok(r) => r.outcome,
        Err(e) => panic!("an unreadable payload fails the gate, not the drive: {e}"),
    };
    assert_eq!(out.status, "failed", "{out:?}");
    assert_eq!(checker.calls(), 0, "nothing to send");
    let j = journal(&p.db);
    let f = failures(&j);
    assert_eq!(f.len(), 1, "{:#?}", j.items);
    assert_eq!(out.item.as_deref(), Some(f[0].id.as_str()));
    assert_eq!(
        f[0].payload.as_deref(),
        Some(held.from_step_run.as_str()),
        "the producer's attempt"
    );
    let v = verdicts(&p.db, &run);
    assert_eq!(v.len(), 1, "{v:#?}");
    assert_eq!(v[0].verdict, "failed");
    assert_eq!(v[0].code.as_deref(), Some("payload"), "{v:#?}");
    let d = delivery_from(&p.db, &run, PRODUCER);
    assert_eq!(d.status, "cancelled");
    assert_ne!(d.review.as_deref(), Some("approved"));
    assert_eq!(
        Reader::open(&p.db)
            .unwrap()
            .run(&run)
            .unwrap()
            .unwrap()
            .status,
        "failed"
    );
    assert!(never_started(&j, GATE));
    fanout::assert_nothing_open(&p.db, &run);
}

// ------------------------------------------------------------ item 11

/// Item 11 (AD-41, D11 at run time): the hand-off's receiving team accepts
/// the sender, but its reviewer's team does not (the pinned snapshot says
/// so): the run is refused before `CreateRun`, like 3.15's unaccepted
/// hand-off: zero runs and step runs, one `handoff.refused` audit entry,
/// no model called.
#[tokio::test]
async fn a_reviewer_whose_team_does_not_accept_the_sender_starts_nothing() {
    let p = project();
    let producer = drafts();
    let checker = says_in_turn(&[approve()]);
    // Into a step of the producer's own team (no receiving accepts
    // needed); the reviewer is of the other team, which does not accept.
    let mut plan = with_review(
        plan(vec![step(PRODUCER, producer.clone()), gate(GATE, never())]),
        into_step(PRODUCER, GATE, &[TEAM], HandOffPayload::Output),
        ai_review(PRODUCER, checker.clone(), 2, None),
    );
    plan.hand_offs[0].unaccepted = vec![OTHER_TEAM.into()];

    let refused = run_plan(&p.store, owner(), "manual", &plan, CancellationToken::new()).await;

    match refused {
        Err(RunError::HandOffRefused { step, teams }) => {
            assert_eq!(step, PRODUCER);
            assert_eq!(teams, vec![OTHER_TEAM.to_string()]);
        }
        other => panic!("refused before CreateRun: {other:?}"),
    }
    let j = journal(&p.db);
    assert!(j.runs.is_empty(), "{:#?}", j.runs);
    assert!(j.steps.is_empty());
    assert_eq!(j.entries("handoff.refused").len(), 1, "{:#?}", j.audit);
    assert_eq!(j.audit.len(), 1, "{:#?}", j.audit);
    assert_eq!(producer.calls() + checker.calls(), 0);
}

// ------------------------------------------------------------ story 3.13, thinking reply budget

/// Windows by model: [`THINKING_MODEL`] is loaded at 32,768 tokens and its
/// listing says it thinks; every other model is not checked.
struct ReviewerThinks;

const THINKING_MODEL: &str = "review-thinks";

impl ContextWindows for ReviewerThinks {
    fn window(&self, _account: String, model: String) -> BoxFuture<WindowRead> {
        Box::pin(async move {
            if model == THINKING_MODEL {
                WindowRead::Known(KnownWindow {
                    tokens: 32768,
                    source: WindowSource::Loaded,
                    warning: None,
                    thinks: true,
                })
            } else {
                WindowRead::NotChecked
            }
        })
    }
}

/// Story 3.13 golden-local fix (owner, 2026-12-04; AD-31): an AI reviewer
/// sets no reply budget, so on a thinking local model its call is sent
/// half the window (16,384 at 32,768), and so is its repair, not the 4,096
/// default each spent thinking in the owner's run.
#[tokio::test]
async fn a_thinking_reviewer_with_no_budget_is_sent_half_its_window() {
    let p = project();
    let producer = texts(&["The draft."]);
    // An unclear first reply, so the one repair is sent too.
    let checker = says_in_turn(&["I think it is fine.".to_string(), approve()]);
    let mut review = ai_review(PRODUCER, checker.clone(), 2, None);
    let reviewer = review.reviewer.as_mut().unwrap();
    reviewer.model = THINKING_MODEL.into();
    reviewer.max_output_tokens = None;
    let plan = RunPlan {
        windows: Some(Arc::new(ReviewerThinks) as Arc<dyn ContextWindows>),
        ..gated_flow(producer.clone(), review)
    };

    let out = drive(&p.store, &plan).await;

    assert_eq!(checker.calls(), 2, "the review and its repair: {out:?}");
    for r in checker.requests() {
        assert_eq!(r.max_output_tokens, 16384);
    }
}
