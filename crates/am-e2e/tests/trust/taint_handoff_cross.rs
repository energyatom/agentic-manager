//! Trust test for epic 3 story 15, owner condition C1 (AD-10, AD-27,
//! AD-41, AD-43; plan matrix rows 7, 8 and 14; owner Q1 (a): a document
//! or rows payload is always fenced and taints its reader, and only an
//! `output` payload from a clean producer is a `TrustedInput`):
//!
//! - A sender that read a fixture-tainted row (3.22's slot) hands its
//!   output on: the delivery, each receiving input and each receiving
//!   attempt are tainted, and the part is fenced under the hand-off's
//!   label.
//! - Taint survives the hand-back, a resume and a re-delivery.
//! - A clean output payload is trusted; a tainted one is fenced under the
//!   same label.
//! - A document or rows payload is never a trusted input, from any
//!   producer.
//! - The delivery and its input carry the taint at rest.
//!
//! FakeLlm only. Written before the hand-off exists (tester, 2026-12-02).
#![forbid(unsafe_code)]

#[path = "../engine/support/mod.rs"]
mod support;

#[path = "../engine/support/fanout.rs"]
mod fanout;

#[path = "../engine/support/handoff.rs"]
mod handoff;

use std::path::Path;
use std::sync::Arc;

use am_domain::{LlmProvider, Part, Taint};
use am_engine::run::{FanOutPlan, RunPlan, StepPlan};
use am_store::{HandOffPayload, Reader, RowRecord};
use am_testkit::{FakeLlm, ScriptedTurn};
use fanout::*;
use handoff::*;
use serde_json::json;
use support::*;

const REPORT: &str = "close-out";
const REPORTED: &str = "The report.";
const DOC: &str = "# Note\n\n- a clean note canary-note-15\n";

/// A fixture-tainted row: run `seed` (a poisoned step) inserts one row of
/// `entries`, which carries taint 1 at rest (3.22's tests seed it so).
async fn tainted_row(p: &Project) -> RowRecord {
    let llm = Arc::new(FakeLlm::new(vec![
        ScriptedTurn::text("recording").tool_call(
            "table_write",
            &insert(json!({ "ref": "r-1", "title": "seeded" })).to_string(),
        ),
        ScriptedTurn::text("recorded"),
    ]));
    let seed = RunPlan {
        workflow: "seed".into(),
        ..plan(vec![poisoned(writing(step("collect", llm)))])
    };
    let outcome = drive(&p.store, &seed).await;
    assert_eq!(outcome.status, "succeeded", "{outcome:?}");
    let row = only_row(&p.db, TABLE);
    assert_eq!(row.taint, Taint::Tainted);
    row
}

/// `send` reading `row` (tainted at rest), saying [`SENT`].
fn tainted_sender(row: &RowRecord) -> StepPlan {
    reading(step(SENDER, texts(&[SENT])), &[row.row_id.as_str()])
}

/// `send` → `spread` (three seats of team side) → `gather` (team side) →
/// `close-out` (team core): `send`'s output handed into `spread`, `gather`'s
/// handed back to `close-out`.
fn fan_flow(send: StepPlan, models: [Arc<FakeLlm>; 3], report: Arc<dyn LlmProvider>) -> RunPlan {
    let branches: Vec<StepPlan> = SEATS
        .iter()
        .zip(models)
        .map(|(seat, m)| received(branch(seat, m)))
        .collect();
    RunPlan {
        fan_outs: vec![FanOutPlan {
            step: FAN.into(),
            branches: branches.clone(),
            max_parallel: 4,
            join: Some(all(&SEATS)),
        }],
        hand_offs: vec![
            into_step(SENDER, FAN, &[OTHER_TEAM], HandOffPayload::Output),
            into_step(FAN_IN, REPORT, &[TEAM], HandOffPayload::Output),
        ],
        ..plan(vec![
            send,
            branches[0].clone(),
            received(fan_in(answers(GATHERED))),
            step(REPORT, report),
        ])
    }
}

fn three_models() -> [Arc<FakeLlm>; 3] {
    [
        answers(&says(SEATS[0])),
        answers(&says(SEATS[1])),
        answers(&says(SEATS[2])),
    ]
}

/// The one part labelled `l` in `request`'s user message is fenced and
/// carries `text`, and no part labelled `l` is trusted.
fn fenced_only(request: &am_domain::ChatRequest, l: &str, text: &str) {
    let parts = user_parts(request);
    assert_eq!(fenced(&parts, l), text);
    assert_eq!(labelled_parts(&parts, l).len(), 1, "{parts:#?}");
    assert!(
        !parts
            .iter()
            .any(|p| matches!(p, Part::Trusted(t) if t.label() == l)),
        "never a TrustedInput"
    );
}

/// T1 (matrix row 7, the ticket): the tainted sender's output taints every
/// receiving branch and enters each fenced.
#[tokio::test]
async fn a_tainted_row_in_the_payload_taints_the_receiving_branch_and_fences_its_part() {
    let p = project();
    let row = tainted_row(&p).await;
    let models = three_models();
    let outcome = drive(
        &p.store,
        &fan_flow(tainted_sender(&row), models.clone(), texts(&[REPORTED])),
    )
    .await;

    assert_eq!(outcome.status, "succeeded", "{outcome:?}");
    let j = journal(&p.db);
    let s = j.attempt(SENDER, 1);
    assert_eq!(s.taint, Taint::Tainted, "the sender read a tainted row");
    let d = delivery_from(&p.db, &outcome.run_id, SENDER);
    assert_eq!(d.taint, Taint::Tainted);
    let l = label(SENDER, 1);
    for (seat, model) in SEATS.iter().zip(&models) {
        let b = branch_row(&j, seat);
        assert_eq!(the_handoff_input(&j, &b.id).taint, Taint::Tainted, "{seat}");
        assert_eq!(b.taint, Taint::Tainted, "{seat}");
        fenced_only(&model.requests()[0], &l, SENT);
    }
}

/// T2 (matrix row 7, the ticket): the fan-in read tainted branches, so its
/// hand-back to `close-out` (the sending department) is tainted: the
/// delivery, `close-out`'s input and attempt; the part fenced.
#[tokio::test]
async fn taint_survives_the_hand_back_to_the_sending_department() {
    let p = project();
    let row = tainted_row(&p).await;
    let report = texts(&[REPORTED]);
    let outcome = drive(
        &p.store,
        &fan_flow(tainted_sender(&row), three_models(), report.clone()),
    )
    .await;

    assert_eq!(outcome.status, "succeeded", "{outcome:?}");
    let j = journal(&p.db);
    assert_eq!(gather_row(&j).taint, Taint::Tainted);
    let d = delivery_from(&p.db, &outcome.run_id, FAN_IN);
    assert_eq!(d.taint, Taint::Tainted);
    let r = j.attempt(REPORT, 1);
    assert_eq!(the_handoff_input(&j, &r.id).taint, Taint::Tainted);
    assert_eq!(r.taint, Taint::Tainted);
    fenced_only(&report.requests()[0], &label(FAN_IN, 1), GATHERED);
}

/// T3: taint survives a resume and a re-delivery. Into a workflow: killed
/// after the sending commit, resumed, delivered twice; the receiving run's
/// first step is tainted and reads the payload fenced. Into a step: killed
/// after the receiver's start, resumed; the resumed request is fenced and
/// the attempt tainted.
#[tokio::test]
async fn taint_survives_resume_and_re_delivery() {
    // Into a workflow.
    let p = project();
    let row = tainted_row(&p).await;
    let build = |row: &RowRecord| {
        sending_to_workflow(
            tainted_sender(row),
            Some(step(AFTER, texts(&["after"]))),
            HandOffPayload::Output,
        )
    };
    let run = kill_on(&p.db, &build(&row), |r: &Reader| {
        r.runs()
            .unwrap()
            .iter()
            .any(|run| !r.deliveries_of_run(&run.id).unwrap().is_empty())
    })
    .await;
    let outcome = resume(&p.db, &run, &build(&row)).await;
    assert_eq!(outcome.status, "succeeded", "{outcome:?}");
    deliver(&p.db);
    deliver(&p.db);
    let d = delivery_from(&p.db, &run, SENDER);
    assert_eq!(d.taint, Taint::Tainted);
    let take = texts(&[TAKEN]);
    let got = start_receiver(&p.store, &receiving(vec![step(TAKER, take.clone())]))
        .await
        .expect("it starts");
    let j = journal(&p.db);
    let t = attempt_in(&p.db, &got.run_id, TAKER);
    assert_eq!(the_handoff_input(&j, &t.id).taint, Taint::Tainted);
    assert_eq!(t.taint, Taint::Tainted);
    fenced_only(&take.requests()[0], &d.label, SENT);

    // Into a step, resumed after the receiver started.
    let p = project();
    let row = tainted_row(&p).await;
    let build = |row: &RowRecord, take: Arc<FakeLlm>| two(tainted_sender(row), step(TAKER, take));
    let run = kill_on(&p.db, &build(&row, texts(&[TAKEN])), |r: &Reader| {
        r.runs().unwrap().iter().any(|run| {
            r.steps(&run.id)
                .unwrap()
                .iter()
                .any(|s| s.step_key == TAKER && s.status == "running")
        })
    })
    .await;
    let take = texts(&[TAKEN]);
    let outcome = resume(&p.db, &run, &build(&row, take.clone())).await;
    assert_eq!(outcome.status, "succeeded", "{outcome:?}");
    let j = journal(&p.db);
    for t in j.attempts(TAKER) {
        assert_eq!(t.taint, Taint::Tainted, "attempt {}", t.attempt);
        for i in handoff_inputs(&j, &t.id) {
            assert_eq!(i.taint, Taint::Tainted);
        }
    }
    for r in take.requests() {
        fenced_only(&r, &label(SENDER, 1), SENT);
    }
}

/// T4 (matrix rows 7 and 8): a clean sender's output arrives as a trusted
/// part labelled `handoff:core/wf/send@1` (delivery taint 0, receiver
/// clean); a poisoned sender's arrives fenced under the very same label
/// (delivery taint 1, receiver tainted).
#[tokio::test]
async fn a_clean_output_payload_is_trusted_and_a_tainted_one_is_fenced_with_the_same_label() {
    let l = label(SENDER, 1);

    let clean = project();
    let take = texts(&[TAKEN]);
    let outcome = drive(
        &clean.store,
        &two(step(SENDER, texts(&[SENT])), step(TAKER, take.clone())),
    )
    .await;
    assert_eq!(outcome.status, "succeeded", "{outcome:?}");
    assert_eq!(
        delivery_from(&clean.db, &outcome.run_id, SENDER).taint,
        Taint::Clean
    );
    let j = journal(&clean.db);
    let t = j.attempt(TAKER, 1);
    assert_eq!(the_handoff_input(&j, &t.id).taint, Taint::Clean);
    assert_eq!(t.taint, Taint::Clean);
    assert_eq!(trusted(&user_parts(&take.requests()[0]), &l).text(), SENT);

    let dirty = project();
    let take = texts(&[TAKEN]);
    let outcome = drive(
        &dirty.store,
        &two(
            poisoned(step(SENDER, texts(&[SENT]))),
            step(TAKER, take.clone()),
        ),
    )
    .await;
    assert_eq!(outcome.status, "succeeded", "{outcome:?}");
    let d = delivery_from(&dirty.db, &outcome.run_id, SENDER);
    assert_eq!(d.taint, Taint::Tainted);
    assert_eq!(d.label, l, "the same label");
    let j = journal(&dirty.db);
    let t = j.attempt(TAKER, 1);
    assert_eq!(the_handoff_input(&j, &t.id).taint, Taint::Tainted);
    assert_eq!(t.taint, Taint::Tainted);
    fenced_only(&take.requests()[0], &l, SENT);
}

/// T5 (AD-10, Q1 (a)): from a clean producer, a document payload enters
/// fenced (its input taint 1, the receiver tainted) and a rows payload
/// enters as fenced row parts and an edge; neither request holds any
/// trusted part.
#[tokio::test]
async fn a_document_or_rows_payload_is_never_a_trusted_input() {
    // A document.
    let p = project();
    let take = texts(&[TAKEN]);
    let outcome = drive(
        &p.store,
        &handing(
            plan(vec![
                documenting(step(SENDER, texts(&[DOC])), DOCUMENT),
                received(step(TAKER, take.clone())),
            ]),
            vec![into_step(SENDER, TAKER, &[OTHER_TEAM], document_payload())],
        ),
    )
    .await;
    assert_eq!(outcome.status, "succeeded", "{outcome:?}");
    let d = delivery_from(&p.db, &outcome.run_id, SENDER);
    assert_eq!(d.taint, Taint::Clean, "the producer was clean");
    let j = journal(&p.db);
    assert_eq!(j.attempt(SENDER, 1).taint, Taint::Clean);
    let t = j.attempt(TAKER, 1);
    assert_eq!(
        the_handoff_input(&j, &t.id).taint,
        Taint::Tainted,
        "fenced data"
    );
    assert_eq!(t.taint, Taint::Tainted);
    let v = versions(&p.db);
    let request = &take.requests()[0];
    fenced_only(request, &d.label, &version_text(&p.db, &v[0].id));
    assert!(no_trusted(&user_parts(request)), "{request:#?}");

    // Rows.
    let p = project();
    let collect = Live::new(
        &p.db,
        vec![
            write(insert(json!({ "ref": "r-1", "title": "clean-row-15" }))),
            say("done"),
        ],
    );
    let take = texts(&[TAKEN]);
    let outcome = drive(
        &p.store,
        &handing(
            plan(vec![
                writing(step(SENDER, collect)),
                received(step(TAKER, take.clone())),
            ]),
            vec![into_step(SENDER, TAKER, &[OTHER_TEAM], rows_payload())],
        ),
    )
    .await;
    assert_eq!(outcome.status, "succeeded", "{outcome:?}");
    let j = journal(&p.db);
    assert_eq!(j.attempt(SENDER, 1).taint, Taint::Clean);
    let t = j.attempt(TAKER, 1);
    assert_eq!(the_handoff_input(&j, &t.id).taint, Taint::Tainted);
    assert_eq!(t.taint, Taint::Tainted);
    let request = &take.requests()[0];
    assert!(no_trusted(&user_parts(request)), "{request:#?}");
    let found = carriers(request, "clean-row-15");
    assert_eq!(found.len(), 1);
    assert!(matches!(found[0], Part::Untrusted(_)));
}

fn taint_at_rest(db: &Path, sql: &str, id: &str) -> Vec<i64> {
    let c = raw(db);
    let mut stmt = c.prepare(sql).unwrap();
    stmt.query_map([id], |r| r.get::<_, i64>(0))
        .unwrap()
        .map(|r| r.unwrap())
        .collect()
}

/// T6 (C1): at rest, the journal marks a tainted delivery 1, its
/// `handoff` input 1 and the reading attempt 1; a clean document's
/// delivery is 0 and its `handoff` input still 1.
#[tokio::test]
async fn a_delivery_and_its_input_are_tainted_at_rest_in_the_journal() {
    let p = project();
    let outcome = drive(
        &p.store,
        &two(
            poisoned(step(SENDER, texts(&[SENT]))),
            step(TAKER, texts(&[TAKEN])),
        ),
    )
    .await;
    assert_eq!(outcome.status, "succeeded", "{outcome:?}");
    let d = delivery_from(&p.db, &outcome.run_id, SENDER);
    let t = journal(&p.db).attempt(TAKER, 1);
    assert_eq!(
        taint_at_rest(
            &p.db,
            "SELECT taint FROM handoff_deliveries WHERE id = ?1",
            &d.id
        ),
        vec![1]
    );
    assert_eq!(
        taint_at_rest(
            &p.db,
            "SELECT taint FROM step_inputs WHERE step_run_id = ?1 AND kind = 'handoff'",
            &t.id
        ),
        vec![1]
    );
    assert_eq!(
        taint_at_rest(&p.db, "SELECT taint FROM step_runs WHERE id = ?1", &t.id),
        vec![1]
    );

    let p = project();
    let outcome = drive(
        &p.store,
        &handing(
            plan(vec![
                documenting(step(SENDER, texts(&[DOC])), DOCUMENT),
                received(step(TAKER, texts(&[TAKEN]))),
            ]),
            vec![into_step(SENDER, TAKER, &[OTHER_TEAM], document_payload())],
        ),
    )
    .await;
    assert_eq!(outcome.status, "succeeded", "{outcome:?}");
    let d = delivery_from(&p.db, &outcome.run_id, SENDER);
    let t = journal(&p.db).attempt(TAKER, 1);
    assert_eq!(
        taint_at_rest(
            &p.db,
            "SELECT taint FROM handoff_deliveries WHERE id = ?1",
            &d.id
        ),
        vec![0]
    );
    assert_eq!(
        taint_at_rest(
            &p.db,
            "SELECT taint FROM step_inputs WHERE step_run_id = ?1 AND kind = 'handoff'",
            &t.id
        ),
        vec![1]
    );
}
