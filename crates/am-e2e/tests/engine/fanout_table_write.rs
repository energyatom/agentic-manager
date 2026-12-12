//! Epic 3 story 14, `table:` on a fan-out step (AD-8, AD-10, AD-11, AD-21,
//! AD-24, AD-40; the ticket, D10 to D13; DR-126, DR-163; matrix rows 15 and
//! 19 to 22; plan F24 to F30): the Company A update workflow's shape, four
//! branches and no fan-in, each branch writing the declared table through
//! ToolGate under 3.23's rules unchanged: its own seat, its own attempt's
//! call sequence, the engine result, idempotency by (branch step run,
//! call_seq), the stale-version refusal as untrusted text, and the
//! declared-table binding. Every counted quantity is per attempt. A run with
//! no fan-in ends when every branch has finished and succeeds only if all
//! did; no branch is cancelled for another's failure.
//!
//! Generic ids (AD-23). The rig is `support/fanout.rs` with `support`'s
//! `Live` models (turns made from the journal when called). Written before
//! the run graph exists (tester, 2026-12-02).
#![forbid(unsafe_code)]

#[path = "support/mod.rs"]
mod support;

#[path = "support/fanout.rs"]
mod fanout;

use std::sync::Arc;
use std::time::Duration;

use am_domain::rows::{RowOp, RowStatus, RowWrite, RowWriter, RowWritten};
use am_domain::{Actor, InboxKind, LlmProvider, Taint};
use am_engine::row_writer::StoreRowWriter;
use am_engine::run::{Limits, RunPlan, StepPlan};
use am_store::Reader;
use fanout::*;
use serde_json::json;
use support::*;

/// Branch `seat` writing `entries`, on `model`.
fn writer(seat: &str, model: Arc<dyn LlmProvider>) -> StepPlan {
    writing(branch(seat, model))
}

/// A model that inserts one row named after `seat`, then says it is done.
fn inserts(p: &Project, seat: &str) -> Arc<Live> {
    Live::new(
        &p.db,
        vec![write(insert(json!({ "ref": seat }))), say(&says(seat))],
    )
}

/// The four-branch update run with no fan-in: `models` in [`FOUR`] order.
fn update_run(models: Vec<Arc<dyn LlmProvider>>) -> RunPlan {
    let branches: Vec<StepPlan> = FOUR
        .iter()
        .zip(models)
        .map(|(seat, m)| writer(seat, m))
        .collect();
    fan_plan(branches, 4, None)
}

fn seat_of(run: &str, seat: &str) -> Actor {
    Actor::Seat {
        seat: seat.into(),
        run: uuid::Uuid::parse_str(run).unwrap(),
        step: FAN.into(),
    }
}

/// F24 (row 19; D11): four branches each write `entries` through ToolGate:
/// each `table_write` lands; its after-image names its own branch step run,
/// its seat and `call_seq` 1 (from 1 per branch), as `Actor::Seat` of that
/// seat; each branch's next request carries the engine result labelled
/// `tool:table_write`; the run succeeds.
#[tokio::test]
async fn each_branch_writes_table_t1_through_toolgate_naming_its_own_step_run_seat_and_call_sequence()
 {
    let p = project();
    let models: Vec<Arc<Live>> = FOUR.iter().map(|s| inserts(&p, s)).collect();
    let plan = update_run(
        models
            .iter()
            .map(|m| m.clone() as Arc<dyn LlmProvider>)
            .collect(),
    );

    let outcome = run(&p, &plan).await;

    assert_eq!(outcome.status, "succeeded", "{outcome:?}");
    assert_eq!(rows_of(&p.db, TABLE).len(), 4);
    let j = journal(&p.db);
    let reader = Reader::open(&p.db).unwrap();
    for (seat, model) in FOUR.iter().zip(&models) {
        let b = branch_row(&j, seat);
        assert_eq!(b.status, "succeeded", "{seat}");
        let calls = j.tool_calls_of(&b.id);
        assert_eq!(calls.len(), 1, "{seat}");
        assert_eq!(calls[0].call_seq, 1, "{seat}: from 1 per branch");
        assert_eq!(calls[0].status, "succeeded");
        let image = row_written_by(&reader, &b.id, 1);
        assert_eq!(image.step_run_id.as_deref(), Some(b.id.as_str()), "{seat}");
        assert_eq!(image.seat.as_deref(), Some(*seat));
        assert_eq!(image.call_seq, Some(1));
        assert_eq!(image.actor, seat_of(&outcome.run_id, seat));
        assert_eq!(data_of(&image.data), json!({ "ref": seat }));
        let results = engine_results(&model.requests()[1]);
        assert_eq!(results.len(), 1, "{seat}: the engine result");
        assert_eq!(results[0].1.label(), WRITE_LABEL);
        assert_eq!(
            reader
                .attempt_writes(&b.id)
                .unwrap()
                .unwrap()
                .table
                .as_deref(),
            Some(TABLE),
            "{seat}: the declared table is journaled on its attempt"
        );
    }
}

/// F25 (row 20): a call repeated within one branch (its key: the branch
/// step run and call_seq) writes once: the port, asked again with the key
/// as that branch's seat, writes nothing and answers the first write.
#[tokio::test]
async fn a_call_repeated_within_one_branch_writes_once() {
    let p = project();
    let models: Vec<Arc<dyn LlmProvider>> = FOUR
        .iter()
        .map(|s| inserts(&p, s) as Arc<dyn LlmProvider>)
        .collect();
    let outcome = run(&p, &update_run(models)).await;
    assert_eq!(outcome.status, "succeeded", "{outcome:?}");
    let j = journal(&p.db);
    let b = branch_row(&j, FOUR[1]);
    let call = j.tool_calls_of(&b.id).remove(0);
    let reader = Reader::open(&p.db).unwrap();
    let first = row_written_by(&reader, &b.id, call.call_seq);
    drop(reader);

    let again = StoreRowWriter::new(&p.store).write_row(
        seat_of(&outcome.run_id, FOUR[1]),
        RowWrite {
            tool_call_id: call.id.clone(),
            step_run_id: b.id.clone(),
            call_seq: call.call_seq,
            table_id: TABLE.into(),
            op: RowOp::Insert {
                row_id: uuid::Uuid::now_v7(),
                data_json: json!({ "ref": "again" }).to_string(),
            },
            taint: Taint::Clean,
        },
    );

    assert_eq!(
        again,
        Ok(RowWritten {
            row_id: uuid::Uuid::parse_str(&first.row_id).unwrap(),
            version: 1,
            status: RowStatus::Inserted,
        })
    );
    assert_eq!(rows_of(&p.db, TABLE).len(), 4, "no fifth row");
    assert_eq!(history_of(&p.db, TABLE, &first.row_id).len(), 1);
    assert_eq!(journal(&p.db).entries("row.written").len(), 4);
}

/// F26 (row 21): `first` writes one row; two branches each update it at
/// version 1: exactly one lands (the row gains one version, two
/// after-images in all); the other's call fails with the stale-version
/// error as an untrusted tool result (`tool:table_write`) naming the row.
/// Since story 4.21 each branch reads the shared row through its declared
/// table at its start, so both branches are tainted.
#[tokio::test]
async fn two_branches_updating_one_row_at_one_version_one_lands_and_the_other_gets_a_stale_version_as_untrusted()
 {
    let p = project();
    let first = Live::new(
        &p.db,
        vec![write(insert(json!({ "ref": "shared" }))), say(FIRST_SAYS)],
    );
    let updates = |title: &'static str| -> Arc<Live> {
        Live::new(
            &p.db,
            vec![
                write_with(move |r| update(&newest_row(r, TABLE), 1, json!({ "title": title }))),
                say("updated"),
            ],
        )
    };
    let (a, b) = (updates("from-north"), updates("from-east"));
    let mut plan = fan_plan(
        vec![writer(FOUR[0], a.clone()), writer(FOUR[1], b.clone())],
        2,
        None,
    );
    plan.steps[0] = writing(step(FIRST, first));

    let outcome = run(&p, &plan).await;

    assert_eq!(
        outcome.status, "succeeded",
        "both branches go on: {outcome:?}"
    );
    let row = only_row(&p.db, TABLE);
    assert_eq!(row.version, 2, "one new version");
    assert_eq!(history_of(&p.db, TABLE, &row.row_id).len(), 2);
    let j = journal(&p.db);
    let mut landed = 0;
    for (seat, model) in [(FOUR[0], &a), (FOUR[1], &b)] {
        let br = branch_row(&j, seat);
        let call = j.tool_calls_of(&br.id).remove(0);
        match call.status.as_str() {
            "succeeded" => {
                landed += 1;
                // Story 4.21 (superseded expectation): each branch reads the
                // shared row through its declared table at its start, so
                // the winner is tainted too (was: it stays clean).
                assert_eq!(
                    br.taint,
                    Taint::Tainted,
                    "{seat}: the winner read the shared row"
                );
                assert!(
                    j.inputs_of(&br.id).iter().any(|i| i.kind == "row"),
                    "{seat}: it read the row through its declared table"
                );
            }
            "failed" => {
                assert_eq!(br.taint, Taint::Tainted, "{seat}: the error taints it");
                let results = tool_results(&model.requests()[1]);
                let (_, data) = results.last().expect("an untrusted result");
                assert_eq!(data.label(), WRITE_LABEL);
                assert!(text_of(data).contains(&row.row_id), "{}", text_of(data));
            }
            other => panic!("{seat}: {other}"),
        }
    }
    assert_eq!(landed, 1, "exactly one lands");
}

/// F27 (row 22; AD-21): a branch naming another table is refused by
/// ToolGate and audited (`toolgate.refused` by its seat); that branch
/// fails; no row lands in the other table; the other branches finish and
/// write (no fan-in: nobody is cancelled), and the run fails with one
/// Failure item naming that branch.
#[tokio::test]
async fn a_branch_naming_another_table_is_refused_and_audited() {
    let p = project();
    let mut models: Vec<Arc<dyn LlmProvider>> = FOUR[..3]
        .iter()
        .map(|s| inserts(&p, s) as Arc<dyn LlmProvider>)
        .collect();
    models.push(Live::new(
        &p.db,
        vec![
            write(insert_into(OTHER_TABLE, json!({ "ref": "elsewhere" }))),
            say("done"),
        ],
    ));

    let outcome = run(&p, &update_run(models)).await;

    assert_eq!(outcome.status, "failed", "{outcome:?}");
    let j = journal(&p.db);
    let west = branch_row(&j, FOUR[3]);
    assert_eq!(west.status, "failed");
    let calls = j.tool_calls_of(&west.id);
    assert_eq!(calls[0].status, "refused", "{calls:#?}");
    let refusals = j.entries("toolgate.refused");
    assert_eq!(refusals.len(), 1, "{refusals:#?}");
    assert!(
        refusals[0]["actor"].to_string().contains(FOUR[3]),
        "{}",
        refusals[0]
    );
    assert!(rows_of(&p.db, OTHER_TABLE).is_empty());
    for seat in &FOUR[..3] {
        assert_eq!(branch_row(&j, seat).status, "succeeded", "{seat}");
    }
    assert_eq!(rows_of(&p.db, TABLE).len(), 3);
    let failures: Vec<_> = j
        .items
        .iter()
        .filter(|i| i.kind == InboxKind::Failure)
        .collect();
    assert_eq!(failures.len(), 1, "{:#?}", j.items);
    assert!(
        failures[0]
            .body
            .words()
            .contains(&format!("branch:{}", FOUR[3]))
    );
}

/// F28 (DR-163, D12): concurrent writes of one step are told apart by seat
/// and step run: the four after-images have four distinct step runs and
/// seats, each `row.written` entry's actor is its own branch's seat, and
/// every branch's after-image names exactly its own attempt.
#[tokio::test]
async fn concurrent_branch_writes_are_told_apart_by_seat_and_step_run() {
    let p = project();
    let models: Vec<Arc<dyn LlmProvider>> = FOUR
        .iter()
        .map(|s| inserts(&p, s) as Arc<dyn LlmProvider>)
        .collect();
    let outcome = run(&p, &update_run(models)).await;
    assert_eq!(outcome.status, "succeeded");
    let j = journal(&p.db);
    let reader = Reader::open(&p.db).unwrap();
    let mut step_runs = std::collections::BTreeSet::new();
    let mut seats = std::collections::BTreeSet::new();
    for seat in FOUR {
        let b = branch_row(&j, seat);
        let image = row_written_by(&reader, &b.id, 1);
        step_runs.insert(image.step_run_id.clone().unwrap());
        seats.insert(image.seat.clone().unwrap());
        assert_eq!(image.seat.as_deref(), Some(seat));
        assert_eq!(image.step_run_id.as_deref(), Some(b.id.as_str()));
    }
    assert_eq!((step_runs.len(), seats.len()), (4, 4));
    let written = j.entries("row.written");
    assert_eq!(written.len(), 4);
    for seat in FOUR {
        assert_eq!(
            written
                .iter()
                .filter(|e| e["actor"].to_string().contains(&format!("\"{seat}\"")))
                .count(),
            1,
            "{seat}: one entry as its own seat: {written:#?}"
        );
    }
}

/// F29 (DR-126, D13): no cap counter is shared between branches: each
/// branch may make one tool call and two turns; four branches make four
/// tool calls and eight turns in all, and every one succeeds.
#[tokio::test]
async fn no_cap_counter_is_shared_between_branches() {
    let p = project();
    let tight = Limits {
        iterations: 2,
        tool_calls: 1,
        wall_clock: Duration::from_secs(600),
    };
    let branches: Vec<StepPlan> = FOUR
        .iter()
        .map(|s| StepPlan {
            limits: tight,
            ..writer(s, inserts(&p, s))
        })
        .collect();
    let plan = fan_plan(branches, 4, None);

    let outcome = run(&p, &plan).await;

    assert_eq!(outcome.status, "succeeded", "{outcome:?}");
    let j = journal(&p.db);
    for seat in FOUR {
        let b = branch_row(&j, seat);
        assert_eq!(b.status, "succeeded", "{seat}");
        assert_eq!(j.tool_calls_of(&b.id).len(), 1);
        assert_eq!(j.calls_of(&b.id).len(), 2);
    }
    assert_eq!(rows_of(&p.db, TABLE).len(), 4);
}

/// F30 (row 15; D10): a fan-out with no fan-in ends when every branch has
/// finished. All succeeding: the run succeeds. One failing: the others are
/// not cancelled (each writes its row and succeeds), the run ends `failed`
/// with exactly one Failure item naming the failed branch.
#[tokio::test]
async fn a_fan_out_with_no_fan_in_ends_when_every_branch_finished_and_succeeds_only_if_all_did() {
    let p = project();
    let models: Vec<Arc<dyn LlmProvider>> = FOUR
        .iter()
        .map(|s| inserts(&p, s) as Arc<dyn LlmProvider>)
        .collect();
    let outcome = run(&p, &update_run(models)).await;
    assert_eq!(outcome.status, "succeeded", "{outcome:?}");
    assert!(
        journal(&p.db)
            .items
            .iter()
            .all(|i| i.kind != InboxKind::Failure)
    );

    let p = project();
    let mut models: Vec<Arc<dyn LlmProvider>> = Vec::new();
    for (i, s) in FOUR.iter().enumerate() {
        if i == 2 {
            models.push(fails());
        } else {
            models.push(Live::new(
                &p.db,
                vec![write(insert(json!({ "ref": s }))), say(&says(s))],
            ));
        }
    }

    let outcome = run(&p, &update_run(models)).await;

    assert_eq!(outcome.status, "failed", "{outcome:?}");
    let j = journal(&p.db);
    assert_eq!(branch_row(&j, FOUR[2]).status, "failed");
    for seat in [FOUR[0], FOUR[1], FOUR[3]] {
        let b = branch_row(&j, seat);
        assert_eq!(b.status, "succeeded", "{seat}: never cancelled for another");
        assert_eq!(b.ended_reason, None);
    }
    assert_eq!(rows_of(&p.db, TABLE).len(), 3);
    let failures: Vec<_> = j
        .items
        .iter()
        .filter(|i| i.kind == InboxKind::Failure)
        .collect();
    assert_eq!(failures.len(), 1, "{:#?}", j.items);
    assert!(
        failures[0]
            .body
            .words()
            .contains(&format!("branch:{}", FOUR[2])),
        "{}",
        failures[0].body.words()
    );
    for seat in [FOUR[0], FOUR[1], FOUR[3]] {
        assert!(!failures[0].body.words().contains(&format!("branch:{seat}")));
    }
    assert_eq!(j.runs[0].status, "failed");
}
