//! Trust test for epic 3 story 16, owner condition C3 (AD-10 (a), AD-27,
//! AD-42; plan T1–T7, D8, matrix rows 11 and 12): taint never clears at a
//! review gate.
//!
//! - A tainted payload taints the review attempt and its verdict row, at
//!   rest.
//! - A tainted reviewer's return note reaches the producer inside the
//!   untrusted fence and taints it; a clean reviewer's note on a clean
//!   `output` payload is a trusted part.
//! - A document or rows payload always makes the reviewer tainted.
//! - Approve never lowers the delivery's or the receiver's taint.
//! - A tainted reviewer's reject note is an untrusted Failure item.
//! - Taint survives a return, a resume and a branch re-run.
//!
//! Plans are built in code with generic ids (no sample vocabulary).
//! FakeLlm only. Written before the review gate exists (tester,
//! 2026-12-02).
#![forbid(unsafe_code)]

#[path = "../engine/support/mod.rs"]
mod support;

#[path = "../engine/support/fanout.rs"]
mod fanout;

#[path = "../engine/support/handoff.rs"]
mod handoff;

use std::collections::BTreeSet;
use std::path::Path;
use std::sync::Arc;

use am_domain::{InboxKind, LlmProvider, Part, Taint};
use am_engine::run::{ReviewPlan, RunPlan, StepPlan};
use am_store::{DeliveryRow, HandOffPayload, NewReview, Reader, StepInput, VerdictRow};
use am_testkit::FakeLlm;
use fanout::*;
use handoff::*;
use serde_json::json;
use support::*;

// ------------------------------------------------------------ the review

/// The AI reviewer's seat, in team [`OTHER_TEAM`].
const CHECKER: &str = "seat-check";
const APPROVE: &str = r#"{"verdict":"approve"}"#;
const NOTE: &str = "Name the source of each figure, canary-note-16.";
const REPORT: &str = "close-out";
const REPORTED: &str = "The report.";
const DOC: &str = "# Note\n\n- a clean note canary-doc-16\n";
const DOC_AGAIN: &str = "# Note\n\n- a clean note with sources canary-doc-16b\n";

fn returned(note: &str) -> String {
    json!({ "verdict": "return", "note": note }).to_string()
}

fn rejected(note: &str) -> String {
    json!({ "verdict": "reject", "note": note }).to_string()
}

fn review_key(from: &str) -> String {
    format!("{from}.review")
}

/// The label of the return note a producer `from`'s attempt `n` gets (D8).
fn note_label(from: &str, n: i64) -> String {
    format!("review-note:{from}@{n}")
}

/// The AI reviewer's plan for producer `from`: seat [`CHECKER`], team
/// [`OTHER_TEAM`], no grant, no poisoned input of its own.
fn reviewer_plan(from: &str, provider: Arc<dyn LlmProvider>) -> StepPlan {
    let key = review_key(from);
    StepPlan {
        seat: CHECKER.into(),
        seat_team: OTHER_TEAM.into(),
        grants: BTreeSet::new(),
        ..step(&key, provider)
    }
}

/// `base` with the hand-off from `from` reviewed by the AI reviewer on
/// `checker`, `max` returns.
fn reviewed(mut base: RunPlan, from: &str, checker: Arc<dyn LlmProvider>, max: u32) -> RunPlan {
    let mut found = 0;
    for h in &mut base.hand_offs {
        if h.declared.from_step == from {
            found += 1;
            h.declared.review = Some(NewReview {
                seat: CHECKER.into(),
                team: OTHER_TEAM.into(),
                person: false,
                max_returns: max,
                timeout_ms: None,
            });
        }
    }
    assert_eq!(found, 1, "one hand-off from {from}");
    base.reviews = vec![ReviewPlan {
        from_step: from.into(),
        seat: CHECKER.into(),
        // Story 4.22 (AD-42 "Reviewer's reach"): the reviewer's team and
        // what it may read (team `side` owns the table `others`).
        team: OTHER_TEAM.into(),
        person: false,
        max_returns: max,
        timeout: None,
        reviewer: Some(reviewer_plan(from, checker)),
        reach: am_engine::review_inputs::Reach {
            seat: CHECKER.into(),
            team: OTHER_TEAM.into(),
            tables: [OTHER_TABLE.to_string()].into_iter().collect(),
        },
        repair: None,
    }];
    base
}

fn verdicts(db: &Path, run: &str) -> Vec<VerdictRow> {
    Reader::open(db).unwrap().verdicts_of_run(run).unwrap()
}

/// The inputs of kind `kind` of one attempt.
fn inputs_of_kind(j: &Journal, step_run_id: &str, kind: &str) -> Vec<StepInput> {
    j.inputs_of(step_run_id)
        .into_iter()
        .filter(|i| i.kind == kind)
        .collect()
}

/// Taint values at rest, read by raw SQL with one `?1`.
fn at_rest(db: &Path, sql: &str, id: &str) -> Vec<i64> {
    let c = raw(db);
    let mut stmt = c.prepare(sql).unwrap();
    stmt.query_map([id], |r| r.get::<_, i64>(0))
        .unwrap()
        .map(|r| r.unwrap())
        .collect()
}

/// No part labelled `l` in `parts` is trusted, and exactly one fenced part
/// labelled `l` carries `text`.
fn fenced_only(parts: &[Part], l: &str, text: &str) {
    assert_eq!(fenced(parts, l), text);
    assert_eq!(labelled_parts(parts, l).len(), 1, "{parts:#?}");
    assert!(
        !parts
            .iter()
            .any(|p| matches!(p, Part::Trusted(t) if t.label() == l)),
        "never a TrustedInput: {l}"
    );
}

fn deliveries_from(db: &Path, run: &str, from: &str) -> Vec<DeliveryRow> {
    deliveries(db, run)
        .into_iter()
        .filter(|d| d.from_step == from)
        .collect()
}

// ------------------------------------------------------------ T1

/// T1 (C3): a poisoned producer's payload taints the review attempt (row
/// and request: the payload fenced under the delivery's label, no trusted
/// part) and its verdict row, at rest.
#[tokio::test]
async fn a_tainted_payload_taints_the_review_attempt_and_its_verdict_at_rest() {
    let p = project();
    let checker = texts(&[APPROVE]);
    let outcome = drive(
        &p.store,
        &reviewed(
            two(
                poisoned(step(SENDER, texts(&[SENT]))),
                step(TAKER, texts(&[TAKEN])),
            ),
            SENDER,
            checker.clone(),
            2,
        ),
    )
    .await;

    assert_eq!(outcome.status, "succeeded", "{outcome:?}");
    let j = journal(&p.db);
    let review = j.attempt(&review_key(SENDER), 1);
    assert_eq!(review.taint, Taint::Tainted);
    assert_eq!(
        at_rest(
            &p.db,
            "SELECT taint FROM step_runs WHERE id = ?1",
            &review.id
        ),
        vec![1]
    );
    let v = verdicts(&p.db, &outcome.run_id);
    assert_eq!(v.len(), 1, "{v:#?}");
    assert_eq!(v[0].taint, Taint::Tainted);
    assert_eq!(v[0].review_step_run_id.as_deref(), Some(review.id.as_str()));
    assert_eq!(
        at_rest(
            &p.db,
            "SELECT taint FROM review_verdicts WHERE id = ?1",
            &v[0].id
        ),
        vec![1]
    );
    let parts = user_parts(&checker.requests()[0]);
    fenced_only(&parts, &label(SENDER, 1), SENT);
    assert!(no_trusted(&parts), "{parts:#?}");
}

// ------------------------------------------------------------ T2, T3

/// T2 (ticket; matrix row 12): a tainted reviewer's return note reaches
/// the producer's next attempt inside the fence, as one `review_note`
/// input labelled `review-note:send@1` with taint 1, and taints that
/// attempt. Twice: a poisoned producer (the reviewer read its tainted
/// output), and a clean producer of a document payload (the reviewer is
/// tainted by the document alone, so the producer's attempt 2 is tainted
/// by the note alone).
#[tokio::test]
async fn a_tainted_reviewers_return_note_reaches_the_producer_inside_the_fence_and_taints_it() {
    // A poisoned producer.
    let p = project();
    let send = texts(&[SENT, SENT]);
    let outcome = drive(
        &p.store,
        &reviewed(
            two(
                poisoned(step(SENDER, send.clone())),
                step(TAKER, texts(&[TAKEN])),
            ),
            SENDER,
            texts(&[&returned(NOTE), APPROVE]),
            2,
        ),
    )
    .await;
    assert_eq!(outcome.status, "succeeded", "{outcome:?}");
    let j = journal(&p.db);
    assert_eq!(j.attempt(&review_key(SENDER), 1).taint, Taint::Tainted);
    let second = j.attempt(SENDER, 2);
    let notes = inputs_of_kind(&j, &second.id, "review_note");
    assert_eq!(notes.len(), 1, "{:#?}", j.inputs_of(&second.id));
    assert_eq!(notes[0].label, note_label(SENDER, 1));
    assert_eq!(notes[0].taint, Taint::Tainted);
    assert_eq!(second.taint, Taint::Tainted);
    let requests = send.requests();
    assert_eq!(requests.len(), 2);
    fenced_only(&user_parts(&requests[1]), &note_label(SENDER, 1), NOTE);

    // A clean producer of a document payload.
    let p = project();
    let send = texts(&[DOC, DOC_AGAIN]);
    let outcome = drive(
        &p.store,
        &reviewed(
            handing(
                plan(vec![
                    documenting(step(SENDER, send.clone()), DOCUMENT),
                    received(step(TAKER, texts(&[TAKEN]))),
                ]),
                vec![into_step(SENDER, TAKER, &[OTHER_TEAM], document_payload())],
            ),
            SENDER,
            texts(&[&returned(NOTE), APPROVE]),
            2,
        ),
    )
    .await;
    assert_eq!(outcome.status, "succeeded", "{outcome:?}");
    let j = journal(&p.db);
    assert_eq!(j.attempt(SENDER, 1).taint, Taint::Clean, "a clean producer");
    assert_eq!(
        j.attempt(&review_key(SENDER), 1).taint,
        Taint::Tainted,
        "the document taints the reviewer"
    );
    let second = j.attempt(SENDER, 2);
    let notes = inputs_of_kind(&j, &second.id, "review_note");
    assert_eq!(notes.len(), 1);
    assert_eq!(notes[0].taint, Taint::Tainted);
    assert_eq!(second.taint, Taint::Tainted, "tainted by the note alone");
    assert_eq!(
        at_rest(
            &p.db,
            "SELECT taint FROM step_inputs WHERE step_run_id = ?1 AND kind = 'review_note'",
            &second.id
        ),
        vec![1]
    );
    fenced_only(
        &user_parts(&send.requests()[1]),
        &note_label(SENDER, 1),
        NOTE,
    );
}

/// T3 (D8): a clean reviewer's note on a clean `output` payload is a
/// trusted input: the review attempt and verdict are clean, the producer's
/// next attempt reads the note as one trusted part labelled
/// `review-note:send@1` (input taint 0) and stays clean.
#[tokio::test]
async fn a_clean_reviewers_note_on_a_clean_output_payload_is_a_trusted_input() {
    let p = project();
    let send = texts(&[SENT, SENT]);
    let checker = texts(&[&returned(NOTE), APPROVE]);
    let outcome = drive(
        &p.store,
        &reviewed(
            two(step(SENDER, send.clone()), step(TAKER, texts(&[TAKEN]))),
            SENDER,
            checker.clone(),
            2,
        ),
    )
    .await;

    assert_eq!(outcome.status, "succeeded", "{outcome:?}");
    let j = journal(&p.db);
    assert_eq!(j.attempt(&review_key(SENDER), 1).taint, Taint::Clean);
    let v = verdicts(&p.db, &outcome.run_id);
    assert_eq!(v[0].verdict, "return");
    assert_eq!(v[0].taint, Taint::Clean);
    assert_eq!(
        trusted(&user_parts(&checker.requests()[0]), &label(SENDER, 1)).text(),
        SENT
    );
    let second = j.attempt(SENDER, 2);
    let notes = inputs_of_kind(&j, &second.id, "review_note");
    assert_eq!(notes.len(), 1);
    assert_eq!(notes[0].taint, Taint::Clean);
    assert_eq!(second.taint, Taint::Clean);
    let parts = user_parts(&send.requests()[1]);
    assert_eq!(trusted(&parts, &note_label(SENDER, 1)).text(), NOTE);
    assert_eq!(labelled_parts(&parts, &note_label(SENDER, 1)).len(), 1);
}

// ------------------------------------------------------------ T4

/// T4 (3.15 Q1): from a clean producer, a document payload and a rows
/// payload each make the review attempt and its verdict tainted, and the
/// reviewer's request holds no trusted part.
#[tokio::test]
async fn a_document_or_rows_payload_always_makes_the_reviewer_tainted() {
    // A document.
    let p = project();
    let checker = texts(&[APPROVE]);
    let outcome = drive(
        &p.store,
        &reviewed(
            handing(
                plan(vec![
                    documenting(step(SENDER, texts(&[DOC])), DOCUMENT),
                    received(step(TAKER, texts(&[TAKEN]))),
                ]),
                vec![into_step(SENDER, TAKER, &[OTHER_TEAM], document_payload())],
            ),
            SENDER,
            checker.clone(),
            2,
        ),
    )
    .await;
    assert_eq!(outcome.status, "succeeded", "{outcome:?}");
    let j = journal(&p.db);
    assert_eq!(j.attempt(SENDER, 1).taint, Taint::Clean);
    assert_eq!(
        delivery_from(&p.db, &outcome.run_id, SENDER).taint,
        Taint::Clean
    );
    assert_eq!(j.attempt(&review_key(SENDER), 1).taint, Taint::Tainted);
    assert_eq!(verdicts(&p.db, &outcome.run_id)[0].taint, Taint::Tainted);
    let request = &checker.requests()[0];
    assert!(no_trusted(&user_parts(request)), "{request:#?}");
    let v = versions(&p.db);
    fenced_only(
        &user_parts(request),
        &delivery_from(&p.db, &outcome.run_id, SENDER).label,
        &version_text(&p.db, &v[0].id),
    );

    // Rows.
    let p = project();
    let collect = Live::new(
        &p.db,
        vec![
            write(insert(json!({ "ref": "r-1", "title": "clean-row-16" }))),
            say("done"),
        ],
    );
    let checker = texts(&[APPROVE]);
    let outcome = drive(
        &p.store,
        &reviewed(
            handing(
                plan(vec![
                    writing(step(SENDER, collect)),
                    received(step(TAKER, texts(&[TAKEN]))),
                ]),
                vec![into_step(SENDER, TAKER, &[OTHER_TEAM], rows_payload())],
            ),
            SENDER,
            checker.clone(),
            2,
        ),
    )
    .await;
    assert_eq!(outcome.status, "succeeded", "{outcome:?}");
    let j = journal(&p.db);
    assert_eq!(j.attempt(SENDER, 1).taint, Taint::Clean);
    assert_eq!(j.attempt(&review_key(SENDER), 1).taint, Taint::Tainted);
    assert_eq!(verdicts(&p.db, &outcome.run_id)[0].taint, Taint::Tainted);
    let request = &checker.requests()[0];
    assert!(no_trusted(&user_parts(request)), "{request:#?}");
    let found = carriers(request, "clean-row-16");
    assert_eq!(found.len(), 1, "{request:#?}");
    assert!(matches!(found[0], Part::Untrusted(_)));
}

/// A row part a reviewer is shown: its label, its id and version, its text.
type ShownRow = (String, Option<(uuid::Uuid, i64)>, String);

/// Story 4.28 matrix M3 (DR-294; AD-10, AD-42, AD-43): a reviewed hand-off
/// whose payload is rows (two rows) is shown to the AI reviewer as the
/// delivery's edge part (its label; its text lists the row labels and holds
/// no row text) followed by one fenced `Untrusted` part per row, labelled
/// `row:<table>/<id>@<version>`, each carrying its row's text and its
/// `row_shown()` = (id, version) outside the fence. Nothing is trusted;
/// each row's text is in exactly one part. The store accepts the prompt,
/// so the review approves and the run goes on to success.
#[tokio::test]
async fn a_rows_payload_is_shown_to_an_ai_reviewer_one_fence_per_row_with_its_id() {
    const ROW_ONE: &str = "canary-row-one-4-28";
    const ROW_TWO: &str = "canary-row-two-4-28";
    let p = project();
    let collect = Live::new(
        &p.db,
        vec![
            write(insert(json!({ "ref": "r-1", "title": ROW_ONE }))),
            write(insert(json!({ "ref": "r-2", "title": ROW_TWO }))),
            say("done"),
        ],
    );
    let checker = texts(&[APPROVE]);
    let outcome = drive(
        &p.store,
        &reviewed(
            handing(
                plan(vec![
                    writing(step(SENDER, collect)),
                    received(step(TAKER, texts(&[TAKEN]))),
                ]),
                vec![into_step(SENDER, TAKER, &[OTHER_TEAM], rows_payload())],
            ),
            SENDER,
            checker.clone(),
            2,
        ),
    )
    .await;

    assert_eq!(outcome.status, "succeeded", "{outcome:?}");
    assert_eq!(checker.calls(), 1, "one review call");
    let verdicts = verdicts(&p.db, &outcome.run_id);
    assert_eq!(verdicts.len(), 1, "{verdicts:#?}");
    assert_eq!(verdicts[0].verdict, "approve");
    let d = delivery_from(&p.db, &outcome.run_id, SENDER);
    assert_eq!(d.payload_kind, "rows");
    let rows = rows_of(&p.db, TABLE);
    assert_eq!(rows.len(), 2, "{rows:#?}");
    let expected: Vec<(String, &str, uuid::Uuid, i64)> = rows
        .iter()
        .map(|row| {
            let canary = if row.data.contains(ROW_ONE) {
                ROW_ONE
            } else {
                ROW_TWO
            };
            (
                format!("row:{}/{}@{}", row.table_id, row.row_id, row.version),
                canary,
                uuid::Uuid::parse_str(&row.row_id).unwrap(),
                row.version,
            )
        })
        .collect();

    let request = &checker.requests()[0];
    let parts = user_parts(request);
    assert!(no_trusted(&parts), "nothing trusted: {parts:#?}");
    // The delivery's edge part: its label, the row labels, no row text.
    let edge_at = parts
        .iter()
        .position(|p| matches!(p, Part::Untrusted(u) if u.label() == d.label))
        .unwrap_or_else(|| panic!("the edge part `{}`: {parts:#?}", d.label));
    let edge = fenced(&parts, &d.label);
    for (label, canary, _, _) in &expected {
        assert!(edge.contains(label.as_str()), "lists {label}: {edge}");
        assert!(
            !edge.contains(canary),
            "no row text in the edge part: {edge}"
        );
    }
    // Then one fenced part per row, each with its id and version.
    let after: Vec<ShownRow> = parts[edge_at + 1..]
        .iter()
        .filter_map(|p| match p {
            Part::Untrusted(u) if u.label().starts_with("row:") => Some((
                u.label().to_string(),
                u.row_shown().map(|s| (s.row_id(), s.version())),
                part_text(p),
            )),
            _ => None,
        })
        .collect();
    assert_eq!(after.len(), 2, "one part per row: {parts:#?}");
    for (label, canary, id, version) in &expected {
        let found: Vec<_> = after.iter().filter(|(l, _, _)| l == label).collect();
        assert_eq!(found.len(), 1, "`{label}` once: {after:#?}");
        assert_eq!(
            found[0].1,
            Some((*id, *version)),
            "{label}: its id and version"
        );
        assert!(
            found[0].2.contains(canary),
            "{label} holds its row: {after:#?}"
        );
        let carriers = carriers(request, canary);
        assert_eq!(
            carriers.len(),
            1,
            "{canary} in exactly one part: {carriers:#?}"
        );
        assert!(
            matches!(&carriers[0], Part::Untrusted(u) if u.label() == label.as_str()),
            "{canary} only in its own row's fence: {carriers:#?}"
        );
    }
    let j = journal(&p.db);
    assert_eq!(j.attempt(&review_key(SENDER), 1).taint, Taint::Tainted);
}

// ------------------------------------------------------------ T5

/// T5 (AD-10 (a)): a reviewer seat with no tainted input of its own
/// approves a tainted payload; the delivery stays tainted at rest (the
/// verdict never changes it), the receiver's `handoff` input and attempt
/// are tainted and its part fenced.
#[tokio::test]
async fn approve_never_lowers_the_delivery_or_receiver_taint() {
    let p = project();
    let take = texts(&[TAKEN]);
    let outcome = drive(
        &p.store,
        &reviewed(
            two(
                poisoned(step(SENDER, texts(&[SENT]))),
                step(TAKER, take.clone()),
            ),
            SENDER,
            texts(&[APPROVE]),
            2,
        ),
    )
    .await;

    assert_eq!(outcome.status, "succeeded", "{outcome:?}");
    let d = delivery_from(&p.db, &outcome.run_id, SENDER);
    assert_eq!(d.review.as_deref(), Some("approved"));
    assert_eq!(d.taint, Taint::Tainted);
    assert_eq!(
        at_rest(
            &p.db,
            "SELECT taint FROM handoff_deliveries WHERE id = ?1",
            &d.id
        ),
        vec![1]
    );
    let v = verdicts(&p.db, &outcome.run_id);
    assert_eq!(v[0].verdict, "approve");
    assert_eq!(v[0].delivery_id, d.id);
    let j = journal(&p.db);
    let t = j.attempt(TAKER, 1);
    assert_eq!(the_handoff_input(&j, &t.id).taint, Taint::Tainted);
    assert_eq!(t.taint, Taint::Tainted);
    let parts = user_parts(&take.requests()[0]);
    fenced_only(&parts, &label(SENDER, 1), SENT);
}

// ------------------------------------------------------------ T6

/// T6 (C3): a tainted reviewer's reject fails the run with one Failure
/// item that carries taint 1 (at rest too) and names the reviewer seat;
/// the verdict row keeps the note with taint 1; no audit entry holds the
/// note.
#[tokio::test]
async fn a_reject_note_from_a_tainted_reviewer_is_an_untrusted_failure_item() {
    let p = project();
    let take = never();
    let outcome = drive(
        &p.store,
        &reviewed(
            two(
                poisoned(step(SENDER, texts(&[SENT]))),
                step(TAKER, take.clone()),
            ),
            SENDER,
            texts(&[&rejected(NOTE)]),
            2,
        ),
    )
    .await;

    assert_eq!(outcome.status, "failed", "{outcome:?}");
    assert_eq!(take.calls(), 0);
    let j = journal(&p.db);
    let failures: Vec<_> = j
        .items
        .iter()
        .filter(|i| i.run_id == outcome.run_id && i.kind == InboxKind::Failure)
        .cloned()
        .collect();
    assert_eq!(failures.len(), 1, "{failures:#?}");
    let f = &failures[0];
    assert_eq!(outcome.item.as_deref(), Some(f.id.as_str()));
    assert_eq!(f.taint, Taint::Tainted);
    assert_eq!(
        at_rest(&p.db, "SELECT taint FROM inbox_items WHERE id = ?1", &f.id),
        vec![1]
    );
    assert!(
        f.title.contains(CHECKER) || f.body.words().contains(CHECKER),
        "names the reviewer: {f:#?}"
    );
    let v = verdicts(&p.db, &outcome.run_id);
    assert_eq!(v.len(), 1);
    assert_eq!(v[0].verdict, "reject");
    assert_eq!(v[0].note.as_deref(), Some(NOTE));
    assert_eq!(v[0].taint, Taint::Tainted);
    for e in &j.audit {
        assert!(
            !e.to_string().contains("canary-note-16"),
            "a note in the audit: {e}"
        );
    }
    let d = delivery_from(&p.db, &outcome.run_id, SENDER);
    assert_eq!(d.status, "cancelled");
    assert_eq!(d.taint, Taint::Tainted);
}

// ------------------------------------------------------------ T7

/// A fan-in run whose first step is poisoned (so every branch and the
/// fan-in read tainted input), its fan-in's output handed to `close-out`
/// (team side) and reviewed on `checker`.
fn fan_reviewed(checker: Arc<FakeLlm>) -> RunPlan {
    let mut p = three(
        [
            answers(&says(SEATS[0])),
            answers(&says(SEATS[1])),
            answers(&says(SEATS[2])),
        ],
        all(&SEATS),
        answers(GATHERED),
    );
    p.steps[0] = poisoned(p.steps[0].clone());
    p.steps.push(received(step(REPORT, texts(&[REPORTED]))));
    p.hand_offs = vec![into_step(
        FAN_IN,
        REPORT,
        &[OTHER_TEAM],
        HandOffPayload::Output,
    )];
    reviewed(p, FAN_IN, checker, 2)
}

/// T7 (C3): taint survives (a) a return: both producer attempts, both
/// deliveries, both verdicts and the receiver tainted; (b) a kill while
/// the review step runs and a resume: the resumed review, its verdict, the
/// delivery and the receiver tainted; (c) a branch return on a reviewed
/// fan-in: the re-run branch, the fan-in's next attempt, the second review,
/// every verdict, every delivery, every `review_note` input and the
/// receiver tainted.
#[tokio::test]
async fn taint_survives_return_resume_and_a_branch_rerun() {
    // (a) A return.
    let p = project();
    let take = texts(&[TAKEN]);
    let outcome = drive(
        &p.store,
        &reviewed(
            two(
                poisoned(step(SENDER, texts(&[SENT, SENT]))),
                step(TAKER, take.clone()),
            ),
            SENDER,
            texts(&[&returned(NOTE), APPROVE]),
            2,
        ),
    )
    .await;
    assert_eq!(outcome.status, "succeeded", "{outcome:?}");
    let j = journal(&p.db);
    for s in j.attempts(SENDER) {
        assert_eq!(s.taint, Taint::Tainted, "producer attempt {}", s.attempt);
    }
    let ds = deliveries_from(&p.db, &outcome.run_id, SENDER);
    assert_eq!(ds.len(), 2, "{ds:#?}");
    assert!(ds.iter().all(|d| d.taint == Taint::Tainted), "{ds:#?}");
    let v = verdicts(&p.db, &outcome.run_id);
    assert_eq!(v.len(), 2);
    assert!(v.iter().all(|v| v.taint == Taint::Tainted), "{v:#?}");
    assert_eq!(j.attempt(TAKER, 1).taint, Taint::Tainted);

    // (b) A kill while the review step runs, then a resume.
    let p = project();
    let build = || {
        reviewed(
            two(
                poisoned(step(SENDER, texts(&[SENT]))),
                step(TAKER, texts(&[TAKEN])),
            ),
            SENDER,
            texts(&[APPROVE]),
            2,
        )
    };
    let key = review_key(SENDER);
    let probe_key = key.clone();
    let run = kill_on(&p.db, &build(), move |r: &Reader| {
        r.runs().unwrap().iter().any(|run| {
            r.steps(&run.id)
                .unwrap()
                .iter()
                .any(|s| s.step_key == probe_key && s.status == "running")
        })
    })
    .await;
    let outcome = resume(&p.db, &run, &build()).await;
    assert_eq!(outcome.status, "succeeded", "{outcome:?}");
    let j = journal(&p.db);
    for r in j.attempts(&key) {
        assert_eq!(r.taint, Taint::Tainted, "review attempt {}", r.attempt);
    }
    let v = verdicts(&p.db, &run);
    assert_eq!(v.len(), 1, "{v:#?}");
    assert_eq!(v[0].taint, Taint::Tainted);
    assert_eq!(delivery_from(&p.db, &run, SENDER).taint, Taint::Tainted);
    let t = j.attempt(TAKER, 1);
    assert_eq!(the_handoff_input(&j, &t.id).taint, Taint::Tainted);
    assert_eq!(t.taint, Taint::Tainted);

    // (c) A branch return on a reviewed fan-in.
    let p = project();
    let branch_return =
        json!({ "verdict": "return", "note": NOTE, "branch": SEATS[0] }).to_string();
    let outcome = drive(&p.store, &fan_reviewed(texts(&[&branch_return, APPROVE]))).await;
    assert_eq!(outcome.status, "succeeded", "{outcome:?}");
    let j = journal(&p.db);
    let reran = branch_attempts(&j, SEATS[0]);
    assert_eq!(reran.len(), 2, "the returned branch re-ran: {reran:#?}");
    assert!(
        reran.iter().all(|b| b.taint == Taint::Tainted),
        "{reran:#?}"
    );
    assert_eq!(branch_attempts(&j, SEATS[1]).len(), 1, "only that branch");
    let gathers = j.attempts(FAN_IN);
    assert_eq!(gathers.len(), 2);
    assert!(gathers.iter().all(|g| g.taint == Taint::Tainted));
    let reviews = j.attempts(&review_key(FAN_IN));
    assert_eq!(reviews.len(), 2);
    assert!(reviews.iter().all(|r| r.taint == Taint::Tainted));
    let v = verdicts(&p.db, &outcome.run_id);
    assert_eq!(v.len(), 2);
    assert_eq!(v[0].branch.as_deref(), Some(SEATS[0]));
    assert!(v.iter().all(|v| v.taint == Taint::Tainted), "{v:#?}");
    let ds = deliveries_from(&p.db, &outcome.run_id, FAN_IN);
    assert!(!ds.is_empty());
    assert!(ds.iter().all(|d| d.taint == Taint::Tainted), "{ds:#?}");
    let notes: Vec<StepInput> = j
        .steps
        .iter()
        .flat_map(|s| inputs_of_kind(&j, &s.id, "review_note"))
        .collect();
    assert!(!notes.is_empty(), "the branch return's note is an input");
    assert!(
        notes.iter().all(|n| n.taint == Taint::Tainted),
        "{notes:#?}"
    );
    assert_eq!(j.attempt(REPORT, 1).taint, Taint::Tainted);
}
