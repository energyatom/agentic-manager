//! Epic 3 story 15, hand-offs into a step of the same run (AD-8, AD-10,
//! AD-27, AD-40, AD-41, AD-43; plan matrix rows 1, 2, 9, 10 and 14, D4,
//! D13; owner Q1 (a): a document or rows payload is always fenced and
//! taints its reader; Q2 (a): a rows payload carries only the rows the
//! sending attempt wrote, read at the commit's seq).
//!
//! The plans are built in code in the shape of the sample's first flow,
//! with generic ids: `compose` (team core) writes the document and hands
//! it into `spread`, a fan-out of three seats of team side; their fan-in
//! `gather` hands its output back to `close-out` (team core).
//!
//! FakeLlm only. Written before the hand-off exists (tester, 2026-12-02).
#![forbid(unsafe_code)]

#[path = "support/mod.rs"]
mod support;

#[path = "support/fanout.rs"]
mod fanout;

#[path = "support/handoff.rs"]
mod handoff;

use std::sync::Arc;
use std::time::Duration;

use am_domain::{LlmProvider, Part, QuestionChoice, Taint};
use am_engine::run::{BranchFailure, FanOutPlan, JoinWait, RunPlan, StepPlan};
use am_store::{HandOffPayload, Reader};
use am_testkit::{FakeLlm, ScriptedTurn};
use fanout::*;
use handoff::*;
use serde_json::json;
use support::*;
use tokio_util::sync::CancellationToken;

/// E4's producer's final reply, which is not the version.
const E4_REPLY: &str = "The producer's reply, not its version. canary-e4-reply";
const PRODUCE: &str = "compose";
const REPORT: &str = "close-out";
/// The document the sender writes (its final message, 3.21).
const DOC_A: &str = "# Document A\n\n- the material every branch reads canary-doc-a-15\n";
/// The document's next version, written by another run after delivery.
const DOC_B: &str = "# Document A\n\n- edited after delivery canary-doc-b-15\n";
const REPORTED: &str = "The report on the consolidated result.";

/// The sample-shaped plan: `compose` (document, team core) → `spread`
/// (three seats of team side on `models`) → `gather` (team side) →
/// `close-out` (team core), with `compose`'s document handed into `spread`
/// and `gather`'s output handed back to `close-out`.
fn flow(
    compose: Arc<dyn LlmProvider>,
    models: [Arc<FakeLlm>; 3],
    join: am_engine::run::JoinPlan,
    gather: Arc<dyn LlmProvider>,
    report: Arc<dyn LlmProvider>,
) -> RunPlan {
    let branches: Vec<StepPlan> = SEATS
        .iter()
        .zip(models)
        .map(|(seat, m)| received(branch(seat, m)))
        .collect();
    let steps = vec![
        documenting(step(PRODUCE, compose), DOCUMENT),
        branches[0].clone(),
        received(fan_in(gather)),
        step(REPORT, report),
    ];
    RunPlan {
        fan_outs: vec![FanOutPlan {
            step: FAN.into(),
            branches,
            max_parallel: 4,
            join: Some(join),
        }],
        hand_offs: vec![
            into_step(PRODUCE, FAN, &[OTHER_TEAM], document_payload()),
            into_step(FAN_IN, REPORT, &[TEAM], HandOffPayload::Output),
        ],
        ..plan(steps)
    }
}

fn three_models() -> [Arc<FakeLlm>; 3] {
    [
        answers(&says(SEATS[0])),
        answers(&says(SEATS[1])),
        answers(&says(SEATS[2])),
    ]
}

/// E1 (matrix row 1, the ticket): `compose`'s document reaches each branch
/// as one `handoff` input labelled `handoff:core/wf/compose@1`, fenced
/// (Q1 (a)) with the delivered version's text; the delivery is one row,
/// `delivered`, into `spread` of the same run.
#[tokio::test]
async fn document_a_from_the_sending_head_reaches_each_branch_as_one_labelled_payload_part() {
    let p = project();
    let models = three_models();
    let outcome = drive(
        &p.store,
        &flow(
            texts(&[DOC_A]),
            models.clone(),
            all(&SEATS),
            answers(GATHERED),
            texts(&[REPORTED]),
        ),
    )
    .await;

    assert_eq!(outcome.status, "succeeded", "{outcome:?}");
    let run = outcome.run_id.clone();
    let d = delivery_from(&p.db, &run, PRODUCE);
    let l = label(PRODUCE, 1);
    assert_eq!(d.label, l);
    assert_eq!(d.payload_kind, "document");
    assert_eq!(d.status, "delivered");
    assert_eq!(d.to_step.as_deref(), Some(FAN));
    assert_eq!(d.to_run.as_deref(), Some(run.as_str()));
    let v = versions(&p.db);
    assert_eq!(v.len(), 1);
    assert_eq!(
        d.payload_document_version.as_deref(),
        Some(v[0].id.as_str())
    );
    let text = version_text(&p.db, &v[0].id);

    let j = journal(&p.db);
    for (seat, model) in SEATS.iter().zip(&models) {
        let b = branch_row(&j, seat);
        let input = the_handoff_input(&j, &b.id);
        assert_eq!(input.label, l, "{seat}");
        assert_eq!(input.taint, Taint::Tainted, "{seat}: fenced data (Q1 (a))");
        assert_eq!(b.taint, Taint::Tainted, "{seat}");
        let parts = user_parts(&model.requests()[0]);
        assert_eq!(
            fenced(&parts, &l),
            text,
            "{seat}: the delivered text, fenced"
        );
        assert_eq!(labelled_parts(&parts, &l).len(), 1, "{seat}: one part");
        assert!(
            !parts
                .iter()
                .any(|p| matches!(p, Part::Trusted(t) if t.label() == l)),
            "{seat}: never a TrustedInput"
        );
    }
}

/// E2 (matrix row 2, the ticket): after the fan-in, `gather`'s output is
/// handed back to `close-out` (team core) as one `handoff` input labelled
/// `handoff:core/wf/gather@1`; it is tainted (the branches read the
/// fenced document), so it arrives fenced; no `step:gather@1` input.
#[tokio::test]
async fn the_consolidated_result_reaches_the_sending_head_after_the_hand_back() {
    let p = project();
    let report = Spy::new(&p.db, texts(&[REPORTED]));
    let outcome = drive(
        &p.store,
        &flow(
            texts(&[DOC_A]),
            three_models(),
            all(&SEATS),
            answers(GATHERED),
            report.clone(),
        ),
    )
    .await;

    assert_eq!(outcome.status, "succeeded", "{outcome:?}");
    let d = delivery_from(&p.db, &outcome.run_id, FAN_IN);
    let l = label(FAN_IN, 1);
    assert_eq!(d.label, l);
    assert_eq!(d.payload_kind, "output");
    assert_eq!(d.to_step.as_deref(), Some(REPORT));
    assert_eq!(d.status, "delivered");
    assert_eq!(d.taint, Taint::Tainted);
    let j = journal(&p.db);
    let g = gather_row(&j);
    assert_eq!(d.payload_step_run.as_deref(), Some(g.id.as_str()));
    let r = j.attempt(REPORT, 1);
    let input = the_handoff_input(&j, &r.id);
    assert_eq!(input.label, l);
    assert_eq!(input.taint, Taint::Tainted);
    assert!(
        !j.inputs_of(&r.id)
            .iter()
            .any(|i| i.label == format!("step:{FAN_IN}@1")),
        "{:#?}",
        j.inputs_of(&r.id)
    );
    assert_eq!(r.taint, Taint::Tainted);
    let parts = user_parts(&report.requests()[0]);
    assert_eq!(fenced(&parts, &l), GATHERED);
}

/// E3 (D4): a step that is the target of a hand-off gets the payload
/// instead of its previous step's output: its inputs are the one `handoff`
/// input, no `step:send@1` input and no part labelled so; a clean output
/// payload arrives as a trusted part under the hand-off's label.
#[tokio::test]
async fn the_receiving_step_gets_the_payload_instead_of_the_previous_steps_output() {
    let p = project();
    let take = texts(&[TAKEN]);
    let outcome = drive(
        &p.store,
        &two(step(SENDER, texts(&[SENT])), step(TAKER, take.clone())),
    )
    .await;

    assert_eq!(outcome.status, "succeeded", "{outcome:?}");
    let j = journal(&p.db);
    let t = j.attempt(TAKER, 1);
    let inputs = j.inputs_of(&t.id);
    assert_eq!(inputs.len(), 1, "{inputs:#?}");
    assert_eq!(inputs[0].kind, "handoff");
    assert_eq!(inputs[0].label, label(SENDER, 1));
    assert_eq!(
        inputs[0].from_step_run, None,
        "found from the delivery, by label"
    );
    assert!(!inputs.iter().any(|i| i.kind == "step_output"));
    let parts = user_parts(&take.requests()[0]);
    assert!(labelled_parts(&parts, &format!("step:{SENDER}@1")).is_empty());
    assert_eq!(trusted(&parts, &label(SENDER, 1)).text(), SENT);
    assert!(
        !j.labels_of(&t.id)
            .iter()
            .any(|l| l == &format!("step:{SENDER}@1"))
    );
}

/// E4 (matrix row 9, the ticket, C1): the document is edited (version 2,
/// by another run) after delivery and before the receiver's resumed
/// attempt reads it; the receiving journal still names version 1, and the
/// resumed attempt's prompt and request carry version 1's text only.
#[tokio::test]
async fn a_document_edited_after_delivery_leaves_the_delivered_version_in_the_receiving_journal() {
    let p = project();
    // Owner answer A (2026-12-02): the producer saves the version with
    // `write_document` and then replies something else, so the delivered
    // version's text and the attempt's output differ.
    let db = p.db.clone();
    let build = |take: Arc<FakeLlm>| {
        let producer = Live::new(
            &db,
            vec![
                ask(vec![(
                    "write_document",
                    serde_json::json!({ "document": DOCUMENT, "markdown": DOC_A }),
                )]),
                say(E4_REPLY),
            ],
        );
        handing(
            plan(vec![
                StepPlan {
                    grants: ["write_document".to_string()].into_iter().collect(),
                    ..documenting(step(PRODUCE, producer), DOCUMENT)
                },
                received(step(TAKER, take)),
            ]),
            vec![into_step(PRODUCE, TAKER, &[OTHER_TEAM], document_payload())],
        )
    };
    let run = kill_on(&p.db, &build(texts(&[TAKEN])), |r: &Reader| {
        r.runs().unwrap().iter().any(|run| {
            r.steps(&run.id)
                .unwrap()
                .iter()
                .any(|s| s.step_key == TAKER && s.status == "running")
        })
    })
    .await;
    let v1 = versions(&p.db);
    assert_eq!(v1.len(), 1);
    let v1_text = version_text(&p.db, &v1[0].id);

    // Another run versions the document again.
    let edit = RunPlan {
        workflow: "edit".into(),
        ..plan(vec![documenting(
            step("rewrite", texts(&[DOC_B])),
            DOCUMENT,
        )])
    };
    let edited = drive(&p.store, &edit).await;
    assert_eq!(edited.status, "succeeded", "{edited:?}");
    assert_eq!(versions(&p.db).len(), 2);

    let take = texts(&[TAKEN]);
    let outcome = resume(&p.db, &run, &build(take.clone())).await;

    assert_eq!(outcome.status, "succeeded", "{outcome:?}");
    let d = delivery_from(&p.db, &run, PRODUCE);
    assert_eq!(
        d.payload_document_version.as_deref(),
        Some(v1[0].id.as_str())
    );
    assert_eq!(d.payload_version, 1);
    let j = journal(&p.db);
    let l = label(PRODUCE, 1);
    for t in j.attempts(TAKER) {
        let input = the_handoff_input(&j, &t.id);
        assert_eq!(input.label, l, "attempt {}", t.attempt);
        // The journal keeps a produced part's text on its own row (AD-43:
        // never stored twice): the version's; the request below shows it.
        for part in j.parts_of(&t.id).iter().filter(|x| x.label == l) {
            assert_eq!(part.text, None, "attempt {}", t.attempt);
        }
    }
    let requests = take.requests();
    assert!(!requests.is_empty());
    for r in &requests {
        let parts = user_parts(r);
        assert_eq!(fenced(&parts, &l), v1_text);
        assert!(carriers(r, "canary-doc-b-15").is_empty(), "never version 2");
        assert!(carriers(r, "canary-e4-reply").is_empty(), "never the reply");
    }
}

/// E5 (matrix row 10, Q2 (a), C1): `collect` writes three rows of
/// `entries` and hands them on (`rows:entries`); one row is updated by
/// another run after the sending commit; the receiver journals one
/// `handoff` edge (no part) and three `row` inputs, each at the delivered
/// row's seq (at most the snapshot seq), and reads the rows as delivered.
#[tokio::test]
async fn a_rows_payload_reaches_the_receiver_through_the_row_slot_pinned_at_the_snapshot_seq() {
    let p = project();
    let titles = ["title-one-15", "title-two-15", "title-three-15"];
    let build = |collect: Arc<Live>, take: Arc<FakeLlm>| {
        handing(
            plan(vec![
                writing(step("collect", collect)),
                received(step(TAKER, take)),
            ]),
            vec![into_step("collect", TAKER, &[OTHER_TEAM], rows_payload())],
        )
    };
    let collect = Live::new(
        &p.db,
        vec![
            ask(titles
                .iter()
                .enumerate()
                .map(|(i, t)| {
                    (
                        "table_write",
                        insert(json!({ "ref": format!("r-{i}"), "title": t })),
                    )
                })
                .collect()),
            say("collected"),
        ],
    );
    let run = kill_on(&p.db, &build(collect, texts(&[TAKEN])), |r: &Reader| {
        r.runs()
            .unwrap()
            .iter()
            .any(|run| !r.deliveries_of_run(&run.id).unwrap().is_empty())
    })
    .await;
    let d = delivery_from(&p.db, &run, "collect");
    assert_eq!(d.payload_kind, "rows");
    assert_eq!(d.payload_table.as_deref(), Some(TABLE));
    let snapshot = d.snapshot_seq.expect("a rows payload has a snapshot seq");
    let delivered = Reader::open(&p.db).unwrap().delivered_rows(&d.id).unwrap();
    assert_eq!(delivered.len(), 3, "{delivered:#?}");

    // Another run changes the first row after the sending commit.
    let target = rows_of(&p.db, TABLE)
        .into_iter()
        .find(|r| data_of(&r.data)["title"] == titles[0])
        .unwrap();
    let editor = Live::new(
        &p.db,
        vec![
            write(update(
                &target.row_id,
                target.version,
                json!({ "title": "CHANGED-AFTER-DELIVERY" }),
            )),
            say("edited"),
        ],
    );
    let edited = drive(
        &p.store,
        &RunPlan {
            workflow: "edit".into(),
            ..plan(vec![writing(step("edit", editor))])
        },
    )
    .await;
    assert_eq!(edited.status, "succeeded", "{edited:?}");

    let take = texts(&[TAKEN]);
    let outcome = resume(
        &p.db,
        &run,
        &build(Live::new(&p.db, vec![say("never again")]), take.clone()),
    )
    .await;

    assert_eq!(outcome.status, "succeeded", "{outcome:?}");
    let j = journal(&p.db);
    let t = j.attempt(TAKER, 1);
    let edge = the_handoff_input(&j, &t.id);
    assert_eq!(edge.label, d.label);
    let rows: Vec<_> = j
        .inputs_of(&t.id)
        .into_iter()
        .filter(|i| i.kind == "row")
        .collect();
    assert_eq!(rows.len(), 3, "{:#?}", j.inputs_of(&t.id));
    let mut seqs: Vec<i64> = rows.iter().map(|i| i.from_row.unwrap()).collect();
    seqs.sort();
    let mut want: Vec<i64> = delivered.iter().map(|r| r.seq).collect();
    want.sort();
    assert_eq!(seqs, want, "each row at its delivered seq");
    assert!(seqs.iter().all(|s| *s <= snapshot));
    let request = &take.requests()[0];
    assert!(carriers(request, "CHANGED-AFTER-DELIVERY").is_empty());
    for title in titles {
        let found = carriers(request, title);
        assert_eq!(found.len(), 1, "{title}");
        assert!(matches!(found[0], Part::Untrusted(_)), "fenced: {title}");
    }
    // The edge's own part (every journaled input is a part, AD-27) is
    // fenced and names the rows by their labels only: no row's data.
    let edge = labelled_parts(&user_parts(request), &d.label);
    assert_eq!(edge.len(), 1, "one part for the edge");
    assert!(matches!(edge[0], Part::Untrusted(_)), "fenced");
    let words = part_text(&edge[0]);
    for title in titles {
        assert!(!words.contains(title), "no row data in the edge: {words}");
    }
}

/// E6 (matrix row 14, D13): a branch retried by a person's Retry (3.14
/// Q1) journals the same delivery on its new attempt: same label, same
/// taint, and the same payload part; the sender delivered once.
#[tokio::test(start_paused = true)]
async fn a_retried_branch_reads_the_same_delivery() {
    let p = project();
    let late = Duration::from_secs(30);
    let one = slow(&says(SEATS[0]), late);
    let two = Arc::new(FakeLlm::new(vec![
        failing_turn(),
        ScriptedTurn::text(says(SEATS[1])),
    ]));
    let three = slow(&says(SEATS[2]), late);
    let branches: Vec<StepPlan> = [(SEATS[0], one), (SEATS[1], two.clone()), (SEATS[2], three)]
        .into_iter()
        .map(|(seat, m)| received(branch(seat, m)))
        .collect();
    let plan = RunPlan {
        fan_outs: vec![FanOutPlan {
            step: FAN.into(),
            branches: branches.clone(),
            max_parallel: 4,
            join: Some(join_of(&SEATS, JoinWait::All, 3, BranchFailure::Ask)),
        }],
        hand_offs: vec![into_step(
            SENDER,
            FAN,
            &[OTHER_TEAM],
            HandOffPayload::Output,
        )],
        ..support::plan(vec![
            step(SENDER, texts(&[SENT])),
            branches[0].clone(),
            received(fan_in(answers(GATHERED))),
        ])
    };
    let waiting = drive(&p.store, &plan).await;
    assert_eq!(waiting.status, "waiting_human", "{waiting:?}");
    answer(
        &p.store,
        &waiting.item.clone().unwrap(),
        QuestionChoice::RetryBranches,
    );

    let outcome =
        am_engine::run::continue_run(&p.store, &waiting.run_id, &plan, CancellationToken::new())
            .await
            .unwrap();

    assert_eq!(outcome.status, "succeeded", "{outcome:?}");
    let j = journal(&p.db);
    let retried = branch_attempts(&j, SEATS[1]);
    assert_eq!(retried.len(), 2, "{retried:#?}");
    let first = the_handoff_input(&j, &retried[0].id);
    let second = the_handoff_input(&j, &retried[1].id);
    assert_eq!(first.label, label(SENDER, 1));
    assert_eq!(second.label, first.label);
    assert_eq!(second.taint, first.taint);
    assert_eq!(
        deliveries(&p.db, &waiting.run_id).len(),
        1,
        "delivered once"
    );
    let requests = two.requests();
    assert_eq!(requests.len(), 2);
    for r in &requests {
        assert_eq!(trusted(&user_parts(r), &label(SENDER, 1)).text(), SENT);
    }
}
