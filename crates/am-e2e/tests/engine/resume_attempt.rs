//! Epic 3 story 9, resume of one attempt (AD-8, AD-9, AD-10, AD-16, AD-19,
//! AD-20, AD-27; owner answers of 2026-12-01: Q1, Q2, Q4, Q5 option 1): the
//! I/O & Edge-Case Matrix rows 1 to 19, 28 and 29 and AC3 and AC6 on the
//! engine, in process.
//!
//! Each test kills a run in process exactly where the row says (the
//! test-only commit probe panics right after the commit that makes the
//! row's state, or the run is aborted while its call hangs: nothing after
//! that point runs and no cleanup is made, so the journal is what a kill -9
//! leaves) and resumes it with `am_engine::resume::resume_run` on a fresh
//! store, on the plan the run pinned. The kills in a real child process are
//! in `resume_kill_transitions.rs`; the CLI in am-app's `resume_cli.rs`.
//!
//! The rig and the API it pins: `support/resume.rs`. No network, no real
//! model. Written before resume exists (tester, 2026-12-01).
#![forbid(unsafe_code)]

#[path = "support/mod.rs"]
mod support;

#[path = "support/resume.rs"]
mod resume_rig;

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use am_domain::{
    ChatOutcome, Decision, HumanActor, InboxKind, Part, REVIEWER_HAT, Role, StopReason, Taint,
    ToolCall,
};
use am_engine::run::{Limits, ModelLink, RunError, RunPlan, StepPlan};
use am_store::{AttemptWrites, Reader, Store, WriteCommand};
use am_testkit::FixtureTool;
use resume_rig::*;
use support::*;
use tokio_util::sync::CancellationToken;

fn fresh_db() -> (tempfile::TempDir, PathBuf) {
    let dir = tempfile::tempdir().unwrap();
    let db = dir.path().join("state.db");
    (dir, db)
}

/// The draft step offered the fixture tool (`fixture_read`) and no table.
fn reading_draft(brain: Arc<Brain>, limits: Limits) -> StepPlan {
    StepPlan {
        grants: [FixtureTool::NAME.to_string()].into_iter().collect(),
        limits,
        ..priced(step("draft", brain))
    }
}

/// A run of [`reading_draft`] and `check`, both on `brain`.
fn reading_plan(brain: Arc<Brain>, limits: Limits) -> RunPlan {
    RunPlan {
        money: eur_money(),
        ..plan(vec![
            reading_draft(brain.clone(), limits),
            priced(step("check", brain)),
        ])
    }
}

/// Story 3.8's registry with backoffs that take no time.
struct NoWait;

impl am_engine::limits::Jitter for NoWait {
    fn below(&self, _ceiling: Duration) -> Duration {
        Duration::ZERO
    }
}

fn no_waits() -> Arc<am_engine::limits::ExecLimits> {
    am_engine::limits::ExecLimits::with_jitter(Arc::new(NoWait))
}

/// Every file under `dir` (the store, its WAL and its shared memory).
fn bytes_under(dir: &Path) -> Vec<(PathBuf, Vec<u8>)> {
    std::fs::read_dir(dir)
        .unwrap()
        .map(|e| e.unwrap().path())
        .filter(|p| p.is_file())
        .map(|p| {
            let b = std::fs::read(&p).unwrap();
            (p, b)
        })
        .collect()
}

fn holds(bytes: &[u8], needle: &str) -> bool {
    bytes.windows(needle.len()).any(|w| w == needle.as_bytes())
}

// ------------------------------------------------------------ rows 1 and 9

/// Rows 1 and 9: killed between steps (`draft` succeeded with its final
/// call's settlement in one transaction, `check` queued, nothing open):
/// `check` starts as a fresh attempt, nothing is lost and the record says
/// so; `draft` is never sent again.
#[tokio::test]
async fn between_steps_the_next_step_starts_fresh_and_nothing_is_lost() {
    let (_dir, db) = fresh_db();
    let run = kill_when(&db, &two_step(Brain::new().arc()), None, |r| {
        step_is(r, "draft", "succeeded") && step_is(r, "check", "queued")
    })
    .await;
    let before = journal(&db);

    let brain = Brain::new().arc();
    let done = resumed(&db, &run, &two_step(brain.clone())).await;

    assert_eq!(done.outcome.status, "succeeded", "{:?}", done.outcome);
    assert!(done.lost.is_empty(), "{:?}", done.lost);
    assert_eq!(brain.calls(), 1, "only check's turn");
    let j = journal(&db);
    assert_eq!(
        j.calls_of(&j.attempt("draft", 1).id),
        before.calls_of(&before.attempt("draft", 1).id)
    );
    assert_eq!(
        j.attempts("check").len(),
        1,
        "a fresh attempt, not a new one"
    );
    let records = Reader::open(&db).unwrap().resumes(&run).unwrap();
    assert_eq!(records.len(), 1);
    assert!(records[0].lost.is_empty());
    assert_eq!(records[0].id, done.resume_id);
    assert_ledger_reconciles(&db, &run);
}

// ------------------------------------------------------------ row 2

/// Row 2 (DR-159): killed after the attempt started (prompt journaled, no
/// call): the prompt is re-assembled at the attempt's journaled start and
/// verified part by part against `prompt_parts`; turn 1 is sent once and its
/// request's parts are the journaled ones.
#[tokio::test]
async fn before_a_call_the_prompt_is_verified_and_turn_one_sent_once() {
    let (_dir, db) = fresh_db();
    let run = kill_when(&db, &two_step(Brain::new().arc()), None, |r| {
        step_is(r, "draft", "running") && calls_of_step(r, "draft").is_empty()
    })
    .await;
    let parts_before = {
        let j = journal(&db);
        j.parts_of(&j.attempt("draft", 1).id)
    };
    assert!(!parts_before.is_empty(), "the prompt was journaled");

    let brain = Brain::new().arc();
    let done = resumed(&db, &run, &two_step(brain.clone())).await;

    assert_eq!(done.outcome.status, "succeeded", "{:?}", done.outcome);
    assert!(done.lost.is_empty());
    assert_eq!(brain.calls(), 3, "draft's two turns and check's one");
    let j = journal(&db);
    let draft = j.attempt("draft", 1);
    let calls = j.calls_of(&draft.id);
    assert_eq!(calls.len(), 2, "{calls:#?}");
    assert_eq!(
        calls.iter().filter(|c| c.turn == Some(1)).count(),
        1,
        "turn 1 once"
    );
    assert_eq!(
        j.parts_of(&draft.id)
            .into_iter()
            .filter(|p| p.call_seq == 0)
            .collect::<Vec<_>>(),
        parts_before
            .into_iter()
            .filter(|p| p.call_seq == 0)
            .collect::<Vec<_>>(),
        "the attempt's prompt is not journaled twice"
    );
    let first = &brain.requests()[0];
    assert!(
        user_parts(first)
            .iter()
            .any(|p| matches!(p, Part::Instruction(i) if i.text() == instruction_of("draft"))),
        "{first:#?}"
    );
}

/// Row 2's error (DR-159): when the re-assembled prompt differs from the
/// journaled one (here the draft's instruction, on the same pinned hash),
/// the step fails in words naming the prompt, and no call is made.
#[tokio::test]
async fn prompt_mismatch_fails_with_no_call() {
    let (_dir, db) = fresh_db();
    let run = kill_when(&db, &two_step(Brain::new().arc()), None, |r| {
        step_is(r, "draft", "running") && calls_of_step(r, "draft").is_empty()
    })
    .await;
    let brain = Brain::new().arc();
    let mut changed = two_step(brain.clone());
    changed.steps[0].instruction = am_domain::Instruction::authored("Do something else.");

    let done = resumed(&db, &run, &changed).await;

    assert_eq!(done.outcome.status, "failed", "{:?}", done.outcome);
    let reason = done.outcome.reason.clone().unwrap_or_default();
    assert!(reason.contains("prompt"), "names the prompt: {reason}");
    assert_eq!(brain.calls(), 0, "no call");
    let j = journal(&db);
    assert!(j.calls.is_empty(), "{:#?}", j.calls);
    assert_eq!(j.attempt("draft", 1).status, "failed");
}

// ------------------------------------------------------------ rows 3 and 4

/// Row 3 (Q1 option 1, Q2): killed with the call reserved and nothing
/// streamed: the call is `lost` and settled at its reservation in both
/// currencies; it is re-issued once, as a `retry` of the same turn on the
/// same link, with its own new reservation; the record names it and its
/// amounts; the ledger reconciles.
#[tokio::test]
async fn in_flight_the_call_is_lost_at_its_reservation_and_reissued_once() {
    let (_dir, db) = fresh_db();
    let first = Brain::new().account("brain-0").hang_before(1).arc();
    let run = kill_in_call(&db, &two_step(first.clone()), &first).await;
    let open = journal(&db).calls.clone();
    assert_eq!(open.len(), 1);
    assert!(!open[0].settled);

    let brain = Brain::new().account("brain-0").arc();
    let done = resumed(&db, &run, &two_step(brain.clone())).await;

    assert_eq!(done.outcome.status, "succeeded", "{:?}", done.outcome);
    assert_eq!(done.lost, vec![open[0].id.clone()]);
    let j = journal(&db);
    let lost = j.calls.iter().find(|c| c.id == open[0].id).unwrap();
    assert_eq!(lost.status, "lost");
    assert!(lost.settled);
    let draft = j.attempt("draft", 1);
    let reissue = j
        .calls_of(&draft.id)
        .into_iter()
        .find(|c| c.turn == Some(1) && c.id != lost.id)
        .expect("turn 1 re-issued");
    assert_eq!(reissue.try_kind, Some(am_store::TryKind::Retry));
    assert_eq!(reissue.account, lost.account);
    assert_eq!(reissue.model, lost.model);
    assert!(reissue.call_seq > lost.call_seq);
    assert_eq!(brain.calls(), 3);
    let ledger = j
        .ledger
        .iter()
        .find(|l| l.model_call_id == lost.id)
        .unwrap();
    assert_eq!(ledger.settled_micro_usd, Some(ledger.reserved_micro_usd));
    assert_eq!(ledger.settled_micro_company, ledger.reserved_micro_company);
    let record = Reader::open(&db).unwrap().resumes(&run).unwrap().remove(0);
    assert_eq!(record.lost, vec![lost.id.clone()]);
    assert_eq!(record.lost_usd, ledger.reserved_micro_usd);
    assert_eq!(Some(record.lost_company), ledger.reserved_micro_company);
    assert_eq!(record.currency, "EUR");
    assert_ledger_reconciles(&db, &run);
    let resumed_entries = j.entries("run.resumed");
    assert_eq!(resumed_entries.len(), 1);
    assert_eq!(
        resumed_entries[0]["actor"]["component"], "resume",
        "{}",
        resumed_entries[0]
    );
}

/// Row 4: killed mid-stream (deltas streamed): as row 3, and the partial
/// text reached nothing at rest: not the store, its WAL, a reply, an
/// output or the audit.
#[tokio::test]
async fn mid_stream_the_partial_text_is_nowhere_at_rest() {
    let (dir, db) = fresh_db();
    let first = Brain::new().hang_after(2, 3).arc();
    let run = kill_in_call(&db, &two_step(first.clone()), &first).await;

    let brain = Brain::new().arc();
    let done = resumed(&db, &run, &two_step(brain.clone())).await;

    assert_eq!(done.outcome.status, "succeeded", "{:?}", done.outcome);
    assert_eq!(done.lost.len(), 1);
    assert_eq!(brain.calls(), 2, "draft's turn 2 again, then check");
    let marker = PARTIAL.trim();
    for (path, bytes) in bytes_under(dir.path()) {
        assert!(
            !holds(&bytes, marker),
            "the partial text in {}",
            path.display()
        );
    }
    let j = journal(&db);
    assert!(j.audit.iter().all(|e| !e.to_string().contains(marker)));
    assert_ledger_reconciles(&db, &run);
}

// ------------------------------------------------------------ rows 5 to 8

/// Row 5 (Q5): killed after a tool turn settled with its reply, before the
/// tool call was journaled: the conversation is rebuilt from the journaled
/// reply; `table_write` runs once; the next turn is sent with the
/// assistant's tool call and its engine result; no settled call is re-sent.
#[tokio::test]
async fn after_a_tool_turn_the_conversation_is_rebuilt_from_the_reply() {
    let (_dir, db) = fresh_db();
    let run = kill_when(&db, &two_step(Brain::new().arc()), None, |r| {
        let calls = calls_of_step(r, "draft");
        calls.len() == 1 && calls[0].settled && tools_of_step(r, "draft").is_empty()
    })
    .await;
    let draft_id = journal(&db).attempt("draft", 1).id;
    let replies = Reader::open(&db).unwrap().turn_replies(&draft_id).unwrap();
    assert_eq!(replies.len(), 1, "the tool turn's reply was journaled");
    assert!(replies[0].tool_calls_json.contains("table_write"));

    let brain = Brain::new().arc();
    let done = resumed(&db, &run, &two_step(brain.clone())).await;

    assert_eq!(done.outcome.status, "succeeded", "{:?}", done.outcome);
    assert!(done.lost.is_empty());
    assert_eq!(
        brain.calls(),
        2,
        "draft's turn 2 and check; turn 1 never again"
    );
    assert_eq!(rows_of(&db, TABLE).len(), 1);
    let turn2 = &brain.requests()[0];
    let assistant = turn2
        .messages
        .iter()
        .find(|m| m.role == Role::Assistant)
        .expect("the rebuilt assistant message");
    assert!(
        assistant
            .parts
            .iter()
            .any(|p| format!("{p:?}").contains("table_write")),
        "{assistant:#?}"
    );
    let results = engine_results(turn2);
    assert_eq!(results.len(), 1, "{turn2:#?}");
    let j = journal(&db);
    let tools = j.tool_calls_of(&draft_id);
    assert_eq!(tools.len(), 1);
    assert_eq!(tools[0].status, "succeeded");
    assert_eq!(
        j.calls_of(&draft_id)
            .iter()
            .filter(|c| c.status == "lost")
            .count(),
        0
    );
}

/// Rows 6 and 38/39's engine side (P5): killed with `table_write` issued and
/// its row write not committed: the row is written once, at the same (step
/// run, call_seq), and the run goes on.
#[tokio::test]
async fn mid_table_write_the_row_is_written_once_at_the_same_call_seq() {
    let (_dir, db) = fresh_db();
    let run = kill_when(&db, &two_step(Brain::new().arc()), None, |r| {
        tools_of_step(r, "draft")
            .iter()
            .any(|t| t.status == "issued")
    })
    .await;
    let issued = {
        let j = journal(&db);
        j.tool_calls_of(&j.attempt("draft", 1).id).remove(0)
    };
    assert!(rows_of(&db, TABLE).is_empty(), "no row yet");

    let brain = Brain::new().arc();
    let done = resumed(&db, &run, &two_step(brain.clone())).await;

    assert_eq!(done.outcome.status, "succeeded", "{:?}", done.outcome);
    let row = only_row(&db, TABLE);
    let history = history_of(&db, TABLE, &row.row_id);
    assert_eq!(history.len(), 1);
    let reader = Reader::open(&db).unwrap();
    let image = row_written_by(&reader, &issued.step_run_id, issued.call_seq);
    assert_eq!(image.row_id, row.row_id);
    let tools = reader.tool_calls(&issued.step_run_id).unwrap();
    assert_eq!(
        tools.len(),
        1,
        "the issued call is the one that wrote: {tools:#?}"
    );
    assert_eq!(tools[0].id, issued.id);
    assert_eq!(tools[0].status, "succeeded");
    assert_eq!(brain.calls(), 2);
}

/// Rows 7 and 38 (P5): killed right after `table_write`'s transaction (row
/// write, receipt and tool finish) committed: no second row and no second
/// after-image; the result the next turn carries is rebuilt from the
/// receipt (`engine_result_of`).
#[tokio::test]
async fn a_committed_table_write_is_rebuilt_from_its_receipt() {
    let (_dir, db) = fresh_db();
    let run = kill_when(&db, &two_step(Brain::new().arc()), None, |r| {
        calls_of_step(r, "draft").len() == 1
            && tools_of_step(r, "draft")
                .iter()
                .any(|t| t.status == "succeeded")
    })
    .await;
    let row = only_row(&db, TABLE);

    let brain = Brain::new().arc();
    let done = resumed(&db, &run, &two_step(brain.clone())).await;

    assert_eq!(done.outcome.status, "succeeded", "{:?}", done.outcome);
    assert_eq!(only_row(&db, TABLE).row_id, row.row_id);
    assert_eq!(history_of(&db, TABLE, &row.row_id).len(), 1);
    let j = journal(&db);
    let draft = j.attempt("draft", 1);
    let tool = j.tool_calls_of(&draft.id).remove(0);
    let reader = Reader::open(&db).unwrap();
    let rebuilt = am_engine::toolgate::engine_result_of(&reader, &draft.id, tool.call_seq)
        .unwrap()
        .expect("a receipt");
    let sent = engine_results(&brain.requests()[0]);
    assert_eq!(sent.len(), 1);
    assert_eq!(sent[0].1, rebuilt);
}

/// Row 8 (AD-8): another tool call left `issued` (the testkit runner) is
/// finished `failed`, "interrupted by a restart", and never run again; the
/// model reads that as an untrusted error result, which taints the attempt.
#[tokio::test]
async fn another_issued_tool_fails_interrupted_by_a_restart() {
    let (_dir, db) = fresh_db();
    let tool = FixtureTool::searching();
    let run = kill_when(
        &db,
        &reading_plan(
            Brain::new().tool(FixtureTool::NAME).arc(),
            Limits::default(),
        ),
        Some(tool.clone()),
        |r| {
            tools_of_step(r, "draft")
                .iter()
                .any(|t| t.status == "issued")
        },
    )
    .await;
    let ran_before = tool.calls();

    let again = FixtureTool::searching();
    let brain = Brain::new().tool(FixtureTool::NAME).arc();
    let done = resume_with(
        &db,
        &run,
        &reading_plan(brain.clone(), Limits::default()),
        again.clone(),
    )
    .await
    .unwrap();

    assert_eq!(done.outcome.status, "succeeded", "{:?}", done.outcome);
    assert_eq!(again.calls(), 0, "never run again");
    assert!(ran_before <= 1);
    let j = journal(&db);
    let draft = j.attempt("draft", 1);
    let tools = j.tool_calls_of(&draft.id);
    assert_eq!(tools.len(), 1);
    assert_eq!(tools[0].status, "failed");
    let results = tool_results(&brain.requests()[0]);
    assert_eq!(results.len(), 1, "{:#?}", brain.requests()[0]);
    assert!(
        text_of(&results[0].1).contains("interrupted by a restart"),
        "{}",
        text_of(&results[0].1)
    );
    assert_eq!(draft.taint, Taint::Tainted);
}

// ------------------------------------------------------------ rows 10 and 11

/// Row 10: every step succeeded and the run's finish was not committed:
/// resume finishes it `succeeded` and sends nothing.
#[tokio::test]
async fn an_unfinished_run_with_every_step_done_is_finished_with_no_call() {
    let (_dir, db) = fresh_db();
    let run = kill_when(&db, &two_step(Brain::new().arc()), None, |r| {
        step_is(r, "check", "succeeded")
    })
    .await;
    assert_eq!(
        Reader::open(&db)
            .unwrap()
            .run(&run)
            .unwrap()
            .unwrap()
            .status,
        "running"
    );

    let brain = Brain::new().arc();
    let done = resumed(&db, &run, &two_step(brain.clone())).await;

    assert_eq!(done.outcome.status, "succeeded");
    assert_eq!(brain.calls(), 0);
    assert_eq!(
        Reader::open(&db)
            .unwrap()
            .run(&run)
            .unwrap()
            .unwrap()
            .status,
        "succeeded"
    );
}

/// Row 11: a step failed and the run's finish was not committed: resume
/// finishes the run `failed` and makes no call.
#[tokio::test]
async fn a_failed_step_with_the_run_unfinished_finishes_it_failed() {
    let (_dir, db) = fresh_db();
    let store = Store::open(&db).unwrap();
    let run = am_store::new_id();
    let w = store.writer();
    w.exec(
        engine(),
        WriteCommand::CreateRun {
            run_id: run.clone(),
            workflow: "wf".into(),
            origin: "manual".into(),
            steps: vec!["draft".into(), "check".into()],
            config_hash: Some(HASH.into()),
            accounts_sha256: None,
            destinations: Vec::new(),
            branches: vec![],
            hand_offs: vec![],
        },
    )
    .unwrap();
    let draft = store.reader().unwrap().steps(&run).unwrap()[0].id.clone();
    w.exec(
        engine(),
        WriteCommand::StartAttempt {
            step_run_id: draft.clone(),
            inputs: vec![],
            taint: Taint::Clean,
            prompt: vec![],
            writes: AttemptWrites {
                seat: "seat-draft".into(),
                table: None,
                document: None,
            },
            started_at: am_store::now(),
        },
    )
    .unwrap();
    w.exec(
        engine(),
        WriteCommand::FinishStep {
            step_run_id: draft,
            status: "failed".into(),
            output: None,
        },
    )
    .unwrap();
    drop(store);

    let brain = Brain::new().arc();
    let done = resumed(&db, &run, &two_step(brain.clone())).await;

    assert_eq!(done.outcome.status, "failed");
    assert_eq!(brain.calls(), 0);
    let reader = Reader::open(&db).unwrap();
    assert_eq!(reader.run(&run).unwrap().unwrap().status, "failed");
    assert_eq!(
        reader.steps(&run).unwrap()[1].status,
        "queued",
        "check never starts"
    );
}

// ------------------------------------------------------------ rows 12 and 13

/// `draft` (no tool), the gate `approve`, then `publish`.
fn gated_plan(brain: Arc<Brain>) -> RunPlan {
    RunPlan {
        money: eur_money(),
        ..plan(vec![
            priced(step("draft", brain.clone())),
            gate("approve", never()),
            priced(step("publish", brain)),
        ])
    }
}

async fn waiting_at_gate(db: &Path) -> (String, String) {
    let store = Store::open(db).unwrap();
    let out = am_engine::run::run_plan(
        &store,
        owner(),
        "manual",
        &gated_plan(Brain::new().tool_turns(0).arc()),
        CancellationToken::new(),
    )
    .await
    .unwrap();
    assert_eq!(out.status, "waiting_human", "{out:?}");
    (out.run_id, out.item.expect("the Review item"))
}

/// Row 12 and P3: a run that only waits at an open gate is not
/// interrupted: resume refuses it in words, writes nothing (no record, no
/// second item) and the gate still waits.
#[tokio::test]
async fn a_run_waiting_at_an_open_gate_is_not_resumed() {
    let (_dir, db) = fresh_db();
    let (run, item) = waiting_at_gate(&db).await;
    let before = journal(&db);

    let brain = Brain::new().tool_turns(0).arc();
    match resume(&db, &run, &gated_plan(brain.clone())).await {
        Err(RunError::NotContinuable(words)) => assert!(!words.is_empty()),
        other => panic!("not interrupted: {:?}", other.map(|r| r.outcome)),
    }

    let now = journal(&db);
    assert_eq!(now.steps, before.steps);
    assert_eq!(now.items, before.items);
    assert_eq!(
        now.items
            .iter()
            .filter(|i| i.kind == InboxKind::Review)
            .count(),
        1
    );
    assert_eq!(now.items[0].id, item);
    assert_eq!(now.items[0].status, "open");
    assert!(Reader::open(&db).unwrap().resumes(&run).unwrap().is_empty());
    assert_eq!(brain.calls(), 0);
}

/// Row 13 (DR-147, AC5's engine side) and P3: a gate resolved and not
/// applied: resume applies the decision once, then drives the run to its
/// end; a second resume finds a finished run and applies nothing.
#[tokio::test]
async fn a_resolved_gate_is_applied_once_then_the_run_goes_on() {
    let (_dir, db) = fresh_db();
    let (run, item) = waiting_at_gate(&db).await;
    {
        let store = Store::open(&db).unwrap();
        store
            .writer()
            .resolve_inbox_item(
                HumanActor::new("owner", REVIEWER_HAT),
                &item,
                Decision::Approve,
                None,
            )
            .unwrap();
    }

    let brain = Brain::new().tool_turns(0).arc();
    let done = resumed(&db, &run, &gated_plan(brain.clone())).await;

    assert_eq!(done.outcome.status, "succeeded", "{:?}", done.outcome);
    assert_eq!(brain.calls(), 1, "publish only");
    let again = resume(&db, &run, &gated_plan(brain.clone())).await;
    assert!(again.is_err(), "a finished run is not resumed");
    let j = journal(&db);
    assert_eq!(j.attempt("approve", 1).status, "succeeded");
    let applied: Vec<_> = j
        .audit
        .iter()
        .filter(|e| {
            e["action"] == "step.finished" && e.to_string().contains(&j.attempt("approve", 1).id)
        })
        .collect();
    assert_eq!(applied.len(), 1, "applied once: {applied:#?}");
    assert_eq!(
        j.items
            .iter()
            .filter(|i| i.kind == InboxKind::Review)
            .count(),
        1
    );
}

// ------------------------------------------------------------ row 14

/// Row 14: killed after a loop-back committed (the producer `looped_back`,
/// new attempts queued): the queued attempts start, and the loop-back count
/// comes from the journal.
#[tokio::test]
async fn after_a_loop_back_the_queued_attempts_start() {
    let (_dir, db) = fresh_db();
    let looped = |review: Arc<am_testkit::FakeLlm>, brain: Arc<Brain>| RunPlan {
        money: eur_money(),
        ..plan(vec![
            priced(step("draft", brain)),
            priced(looping("review", review, "draft", 2)),
        ])
    };
    let run = kill_when(
        &db,
        &looped(
            texts(&[r#"{"reasons":["again"]}"#, r#"{"reasons":[]}"#]),
            Brain::new().tool_turns(0).arc(),
        ),
        None,
        |r| {
            r.runs().unwrap().first().is_some_and(|run| {
                r.steps(&run.id)
                    .unwrap()
                    .iter()
                    .any(|s| s.step_key == "review" && s.status == "looped_back")
            })
        },
    )
    .await;

    let review = texts(&[r#"{"reasons":[]}"#]);
    let brain = Brain::new().tool_turns(0).arc();
    let done = resumed(&db, &run, &looped(review.clone(), brain.clone())).await;

    assert_eq!(done.outcome.status, "succeeded", "{:?}", done.outcome);
    assert_eq!((brain.calls(), review.calls()), (1, 1));
    let j = journal(&db);
    assert_eq!(
        j.shape(),
        vec![
            ("draft".to_string(), 1, "succeeded".to_string()),
            ("draft".to_string(), 2, "succeeded".to_string()),
            ("review".to_string(), 1, "looped_back".to_string()),
            ("review".to_string(), 2, "succeeded".to_string()),
        ]
    );
}

// ------------------------------------------------------------ rows 15 to 18

/// Row 15 and AC6 (Q4, DR-124): an attempt with 2 of 3 turns settled and
/// turn 3 lost: the re-issued turn 3 is the last turn the cap allows (the
/// lost try used none), counted from the journal in a new store.
#[tokio::test]
async fn the_lost_try_uses_no_turn_and_the_cap_counts_from_the_journal() {
    let (_dir, db) = fresh_db();
    let three = Limits {
        iterations: 3,
        ..Limits::default()
    };
    let tool = FixtureTool::searching();
    let first = Brain::new()
        .tool(FixtureTool::NAME)
        .tool_turns(2)
        .hang_before(3)
        .arc();
    let run = kill_in_call_with(
        &db,
        &reading_plan(first.clone(), three),
        &first,
        Some(tool.clone()),
    )
    .await;

    // Turn 3 asks for the tool again: a fourth turn would pass the cap.
    let brain = Brain::new().tool(FixtureTool::NAME).tool_turns(3).arc();
    let done = resume_with(
        &db,
        &run,
        &reading_plan(brain.clone(), three),
        FixtureTool::searching(),
    )
    .await
    .unwrap();

    assert_eq!(done.outcome.status, "failed", "{:?}", done.outcome);
    let j = journal(&db);
    let draft = j.attempt("draft", 1);
    let calls = j.calls_of(&draft.id);
    let turns: Vec<Option<i64>> = calls.iter().map(|c| c.turn).collect();
    assert_eq!(
        turns,
        vec![Some(1), Some(2), Some(3), Some(3)],
        "{calls:#?}"
    );
    assert_eq!(brain.calls(), 1, "the re-issued turn 3 only");
    let failures: Vec<_> = j
        .items
        .iter()
        .filter(|i| i.kind == InboxKind::Failure)
        .collect();
    assert_eq!(failures.len(), 1, "{failures:#?}");
    assert!(
        failures[0].body.words().contains("iterations"),
        "{}",
        failures[0].body.words()
    );

    // The same kill, resumed with a model that answers on turn 3: done.
    let (_dir2, db2) = fresh_db();
    let first = Brain::new()
        .tool(FixtureTool::NAME)
        .tool_turns(2)
        .hang_before(3)
        .arc();
    let run2 = kill_in_call_with(
        &db2,
        &reading_plan(first.clone(), three),
        &first,
        Some(FixtureTool::searching()),
    )
    .await;
    let brain = Brain::new().tool(FixtureTool::NAME).tool_turns(2).arc();
    let done = resume_with(
        &db2,
        &run2,
        &reading_plan(brain, three),
        FixtureTool::searching(),
    )
    .await
    .unwrap();
    assert_eq!(done.outcome.status, "succeeded", "{:?}", done.outcome);
}

/// Row 16 and AC6 (Q4, DR-136): the wall clock left is the cap minus the
/// time the attempt ran before the kill (its journaled start to its last
/// journal write); the down-time does not count. A 3 s cap, 1 s used, 3.5 s
/// down: the resumed attempt is not failed at once, and a resumed call that
/// hangs fails at the cap 2 s after the resume. Story 3.12: on paused time,
/// with the journal stamped from the same clock, so load cannot move it
/// (it once failed at 1.08 s and at 3.725 s on real time).
#[tokio::test(start_paused = true)]
async fn the_down_time_does_not_count_against_the_wall_clock() {
    writer_clock_on_paused_time();
    let cap = Limits {
        wall_clock: Duration::from_secs(3),
        ..Limits::default()
    };
    let used = Duration::from_millis(500);

    // Resumed with a model that answers: it succeeds.
    let (_dir, db) = fresh_db();
    let first = Brain::new()
        .tool(FixtureTool::NAME)
        .tool_turns(2)
        .delay(used)
        .hang_before(3)
        .arc();
    let run = kill_in_call_with(
        &db,
        &reading_plan(first.clone(), cap),
        &first,
        Some(FixtureTool::searching()),
    )
    .await;
    tokio::time::sleep(Duration::from_millis(3_500)).await;
    let brain = Brain::new().tool(FixtureTool::NAME).tool_turns(2).arc();
    let done = resume_with(
        &db,
        &run,
        &reading_plan(brain, cap),
        FixtureTool::searching(),
    )
    .await
    .unwrap();
    assert_eq!(
        done.outcome.status, "succeeded",
        "down-time is not counted: {:?}",
        done.outcome
    );

    // Resumed with a model that hangs: it fails at the cap with what was
    // left, not the whole cap and not at once.
    let (_dir2, db2) = fresh_db();
    let first = Brain::new()
        .tool(FixtureTool::NAME)
        .tool_turns(2)
        .delay(used)
        .hang_before(3)
        .arc();
    let run2 = kill_in_call_with(
        &db2,
        &reading_plan(first.clone(), cap),
        &first,
        Some(FixtureTool::searching()),
    )
    .await;
    tokio::time::sleep(Duration::from_millis(3_500)).await;
    let hanging = Brain::new()
        .tool(FixtureTool::NAME)
        .tool_turns(2)
        .hang_before(1)
        .arc();
    let started = tokio::time::Instant::now();
    let done = resume_with(
        &db2,
        &run2,
        &reading_plan(hanging, cap),
        FixtureTool::searching(),
    )
    .await
    .unwrap();
    let took = started.elapsed();
    assert_eq!(done.outcome.status, "failed", "{:?}", done.outcome);
    assert!(
        took >= Duration::from_millis(1_990) && took <= Duration::from_millis(2_050),
        "2 s were left (3 s cap, 1 s used, the 3.5 s down not counted): {took:?}"
    );
    let j = journal(&db2);
    let failure = j
        .items
        .iter()
        .find(|i| i.kind == InboxKind::Failure)
        .expect("a Failure item");
    assert!(
        failure.body.words().contains("wall_clock"),
        "{}",
        failure.body.words()
    );
}

/// Row 17 (Q4): a lost retry (try 2 of 3 on link 0) does not count against
/// the 3 tries: the re-issue is a retry on link 0 and, when it fails
/// transiently, one more retry is still allowed.
#[tokio::test]
async fn a_lost_retry_does_not_count_against_the_tries() {
    let (_dir, db) = fresh_db();
    let first = Brain::new()
        .account("brain-0")
        .fail_at(1, 503)
        .hang_before(2)
        .arc();
    let plan_of = |b: Arc<Brain>| RunPlan {
        limits: no_waits(),
        ..two_step(b)
    };
    let run = kill_in_call(&db, &plan_of(first.clone()), &first).await;

    let brain = Brain::new().account("brain-0").fail_at(1, 503).arc();
    let done = resumed(&db, &run, &plan_of(brain.clone())).await;

    assert_eq!(done.outcome.status, "succeeded", "{:?}", done.outcome);
    let j = journal(&db);
    let draft = j.attempt("draft", 1);
    let turn1: Vec<_> = j
        .calls_of(&draft.id)
        .into_iter()
        .filter(|c| c.turn == Some(1))
        .collect();
    assert_eq!(turn1.len(), 4, "503, lost, 503, served: {turn1:#?}");
    assert_eq!(turn1[1].status, "lost");
    assert!(
        turn1
            .iter()
            .all(|c| c.account.as_deref() == Some("brain-0"))
    );
    assert!(
        turn1[1..]
            .iter()
            .all(|c| c.try_kind == Some(am_store::TryKind::Retry))
    );
    assert_ledger_reconciles(&db, &run);
}

/// Row 18 (Q4, sticky link): a lost try on fallback link 1 is re-issued on
/// link 1, read from the journal; link 0 is not tried again.
#[tokio::test]
async fn a_lost_try_on_a_fallback_is_reissued_on_the_same_link() {
    let (_dir, db) = fresh_db();
    let chained = |zero: Arc<Brain>, one: Arc<Brain>, other: Arc<Brain>| {
        let mut p = two_step(other);
        p.steps[0].provider = zero;
        p.steps[0].fallbacks = vec![ModelLink {
            account: "brain-1".into(),
            model: "model-one".into(),
            display: "Brain One".into(),
            provider: one,
            price: cloud(),
        }];
        p
    };
    let zero = Brain::new().account("brain-0").fail_at(1, 401).arc();
    let one = Brain::new().account("brain-1").hang_before(1).arc();
    let run = kill_in_call(&db, &chained(zero, one.clone(), Brain::new().arc()), &one).await;
    let lost = journal(&db).calls.into_iter().find(|c| !c.settled).unwrap();
    assert_eq!(lost.account.as_deref(), Some("brain-1"));

    let zero = Brain::new().account("brain-0").arc();
    let one = Brain::new().account("brain-1").arc();
    let done = resumed(
        &db,
        &run,
        &chained(zero.clone(), one.clone(), Brain::new().arc()),
    )
    .await;

    assert_eq!(done.outcome.status, "succeeded", "{:?}", done.outcome);
    assert_eq!(zero.calls(), 0, "link 0 is not tried again");
    assert!(one.calls() >= 1);
    let j = journal(&db);
    let reissue = j
        .calls
        .iter()
        .find(|c| {
            c.turn == Some(1) && c.step_run_id == lost.step_run_id && c.call_seq > lost.call_seq
        })
        .unwrap();
    assert_eq!(reissue.account.as_deref(), Some("brain-1"));
    assert_eq!(reissue.try_kind, Some(am_store::TryKind::Retry));
}

// ------------------------------------------------ story 12.67, point 5

const HIDDEN_ZERO: &str = "sk-Q7zcanary9";
const HIDDEN_ONE: &str = "Q7z4canary8Kd02w9KxTm31PbV5canar";

/// `two_step` whose `draft` has link 0 (`models[0]` on `zero`) and one
/// fallback (`models[1]` on `one`, whose Account is `account`).
fn two_models(
    models: [&str; 2],
    zero: &Arc<Brain>,
    (account, one): (&str, &Arc<Brain>),
) -> RunPlan {
    let mut p = two_step(Brain::new().arc());
    p.steps[0].provider = zero.clone();
    p.steps[0].model = models[0].into();
    p.steps[0].fallbacks = vec![ModelLink {
        account: account.into(),
        model: models[1].into(),
        display: "The fallback".into(),
        provider: one.clone(),
        price: cloud(),
    }];
    p
}

/// Killed while link 1 is called, after link 0 refused the key.
async fn killed_on_the_fallback(db: &Path, models: [&str; 2], account: &str) -> String {
    let zero = Brain::new().account("one-account").fail_at(1, 401).arc();
    let one = Brain::new().account(account).hang_before(1).arc();
    let run = kill_in_call(db, &two_models(models, &zero, (account, &one)), &one).await;
    assert_eq!((zero.calls(), one.calls()), (1, 1));
    run
}

/// The calls of the run resumed on fresh models, by link, and its end.
async fn resumed_on(
    db: &Path,
    run: &str,
    models: [&str; 2],
    account: &str,
) -> (usize, usize, String) {
    let zero = Brain::new().account("one-account").arc();
    let one = Brain::new().account(account).arc();
    let done = resumed(db, run, &two_models(models, &zero, (account, &one))).await;
    (zero.calls(), one.calls(), done.outcome.status)
}

/// A chain of three hidden models of one Account, killed after one switch: a
/// link that was skipped leaves no row, so the switch may have been to link 1
/// or to link 2. The resume cannot tell, so it calls no model, and the Inbox
/// asks the person.
#[tokio::test]
async fn a_resume_does_not_guess_between_two_hidden_models_of_an_account() {
    let (dir, db) = fresh_db();
    let chain = |zero: &Arc<Brain>, one: &Arc<Brain>, two: &Arc<Brain>| {
        let mut p = two_models([HIDDEN_ZERO, HIDDEN_ONE], zero, ("one-account", one));
        p.steps[0].fallbacks.push(ModelLink {
            account: "one-account".into(),
            model: "vendor/sk-Q7zcanary9".into(),
            display: "The last".into(),
            provider: two.clone(),
            price: cloud(),
        });
        p
    };
    let brain = || Brain::new().account("one-account");
    let (zero, one) = (brain().fail_at(1, 401).arc(), brain().hang_before(1).arc());
    let run = kill_in_call(&db, &chain(&zero, &one, &brain().arc()), &one).await;

    let fresh = [brain().arc(), brain().arc(), brain().arc()];
    let done = resumed(&db, &run, &chain(&fresh[0], &fresh[1], &fresh[2])).await;

    let called: Vec<usize> = fresh.iter().map(|b| b.calls()).collect();
    assert_eq!(called, [0, 0, 0], "no model is called");
    assert_eq!(done.outcome.status, "failed");
    let j = journal(&db);
    assert!(j.calls.iter().all(|c| c.settled), "{:#?}", j.calls);
    assert_eq!(j.calls.len(), 2, "no new call: {:#?}", j.calls);
    let asks: Vec<_> = j
        .items
        .iter()
        .filter(|i| i.kind == InboxKind::Failure)
        .collect();
    assert_eq!(asks.len(), 1, "{:#?}", j.items);
    let words = format!("{:?}", asks[0]);
    for part in ["two models", "one-account", "nothing was sent"] {
        assert!(words.contains(part), "{part}: {words}");
    }
    for (path, bytes) in bytes_under(dir.path()) {
        assert!(!holds(&bytes, "Q7z"), "a canary in {}", path.display());
    }
    assert_ledger_reconciles(&db, &run);
}

/// Two hidden models of one Account, killed on link 1 in the turn after the
/// switch: a turn's first try stays on its link, or is back on link 0 when
/// its request holds a file, and the journal does not say which. The resume
/// cannot tell, so it calls neither, and the Inbox asks the person.
#[tokio::test]
async fn a_resume_does_not_guess_on_a_turn_after_the_switch() {
    let (_dir, db) = fresh_db();
    let models = [HIDDEN_ZERO, HIDDEN_ONE];
    let zero = Brain::new().account("one-account").fail_at(1, 401).arc();
    let one = Brain::new().account("one-account").hang_before(2).arc();
    let plan = two_models(models, &zero, ("one-account", &one));
    let run = kill_in_call(&db, &plan, &one).await;
    assert_eq!((zero.calls(), one.calls()), (1, 2));
    let last = journal(&db).calls.into_iter().max_by_key(|c| c.call_seq);
    let last = last.unwrap();
    assert_eq!(
        (last.turn, last.try_kind),
        (Some(2), Some(am_store::TryKind::First))
    );

    let (zero, one, status) = resumed_on(&db, &run, models, "one-account").await;

    assert_eq!((zero, one), (0, 0), "no model is called");
    assert_eq!(status, "failed");
    let j = journal(&db);
    assert_eq!(j.calls.len(), 3, "no new call: {:#?}", j.calls);
    let asks: Vec<_> = j
        .items
        .iter()
        .filter(|i| i.kind == InboxKind::Failure)
        .collect();
    assert_eq!(asks.len(), 1, "{:#?}", j.items);
    let words = format!("{:?}", asks[0]);
    assert!(words.contains("two models"), "{words}");
    assert!(!words.contains("Q7z"), "{words}");
    assert_ledger_reconciles(&db, &run);
}

/// Two hidden models of one Account, killed on link 0, in its first call and
/// after a served turn: no try was a switch, so the run is still on link 0.
#[tokio::test]
async fn a_resume_stays_on_the_first_of_two_hidden_models() {
    let models = [HIDDEN_ZERO, HIDDEN_ONE];
    for call in [1, 2] {
        let (_dir, db) = fresh_db();
        let zero = Brain::new().account("one-account").hang_before(call).arc();
        let one = Brain::new().account("one-account").arc();
        let run = kill_in_call(
            &db,
            &two_models(models, &zero, ("one-account", &one)),
            &zero,
        )
        .await;
        let (zero, one, status) = resumed_on(&db, &run, models, "one-account").await;
        assert_eq!((one, status.as_str()), (0, "succeeded"), "call {call}");
        assert!(zero >= 1, "call {call}");
    }
}

/// What can be told goes on as before: by the one switch a chain of two has,
/// by the Account, by the one name that is hidden, and by the names an older
/// row still holds.
#[tokio::test]
async fn a_resume_goes_on_when_the_hidden_model_can_be_told() {
    for (models, account) in [
        ([HIDDEN_ZERO, HIDDEN_ONE], "one-account"),
        ([HIDDEN_ZERO, HIDDEN_ONE], "another-account"),
        (["example-local", HIDDEN_ONE], "one-account"),
        ([HIDDEN_ONE, HIDDEN_ONE], "another-account"),
    ] {
        let (_dir, db) = fresh_db();
        let run = killed_on_the_fallback(&db, models, account).await;
        let (zero, one, status) = resumed_on(&db, &run, models, account).await;
        assert_eq!(status, "succeeded", "{models:?} on {account}");
        assert_eq!(zero, 0, "{models:?} on {account}");
        assert!(one >= 1, "{models:?} on {account}");
    }

    let (_dir, db) = fresh_db();
    let models = [HIDDEN_ZERO, HIDDEN_ONE];
    let run = killed_on_the_fallback(&db, models, "one-account").await;
    let older = rusqlite::Connection::open(&db).unwrap();
    drop_triggers(&older, "model_calls");
    for (seq, model) in [(1, HIDDEN_ZERO), (2, HIDDEN_ONE)] {
        let n = older
            .execute(
                "UPDATE model_calls SET model = ?1 WHERE call_seq = ?2",
                rusqlite::params![model, seq],
            )
            .unwrap();
        assert_eq!(n, 1, "the row of call {seq}");
    }
    drop(older);
    let (zero, one, status) = resumed_on(&db, &run, models, "one-account").await;
    assert_eq!((zero, status.as_str()), (0, "succeeded"));
    assert!(one >= 1);
}

// ------------------------------------------------------------ row 19

/// Row 19 (AD-16): a plan from another snapshot is refused naming both
/// hashes, and nothing is written: the open call stays open, no record.
#[tokio::test]
async fn a_changed_config_holds_the_run_and_writes_nothing() {
    let (_dir, db) = fresh_db();
    let first = Brain::new().hang_before(1).arc();
    let run = kill_in_call(&db, &two_step(first.clone()), &first).await;
    let before = journal(&db);
    let now = "f".repeat(64);
    let other = RunPlan {
        config_hash: now.clone(),
        ..two_step(Brain::new().arc())
    };

    match resume(&db, &run, &other).await {
        Err(RunError::ConfigChanged { pinned, now: given }) => {
            assert_eq!(pinned, HASH);
            assert_eq!(given, now);
        }
        other => panic!("held: {:?}", other.map(|r| r.outcome)),
    }

    let j = journal(&db);
    assert_eq!(j.calls, before.calls);
    assert_eq!(j.steps, before.steps);
    assert_eq!(j.ledger, before.ledger);
    assert!(Reader::open(&db).unwrap().resumes(&run).unwrap().is_empty());
}

// ------------------------------------------------------------ AC3, row 28

/// AC3 and row 28 (P1): after a resume, the guard is unchanged: a started
/// attempt's move back to `queued` aborts with its trigger's words and the
/// row is unchanged.
#[tokio::test]
async fn guard_still_refuses_a_move_back_to_queued() {
    let (_dir, db) = fresh_db();
    let first = Brain::new().hang_before(1).arc();
    let run = kill_in_call(&db, &two_step(first.clone()), &first).await;
    resumed(&db, &run, &two_step(Brain::new().arc())).await;
    let draft = journal(&db).attempt("draft", 1);

    let refused = rusqlite::Connection::open(&db).unwrap().execute(
        "UPDATE step_runs SET status = 'queued' WHERE id = ?1",
        rusqlite::params![draft.id],
    );

    let words = refused.expect_err("the guard").to_string();
    assert!(
        words.contains("an attempt never goes back to queued"),
        "{words}"
    );
    assert_eq!(journal(&db).attempt("draft", 1), draft);
}

// ------------------------------------------------------------ row 29

/// Row 29: a version-15 database whose attempt has two settled turns and no
/// journaled replies migrates to 16; its resume fails the step in words
/// ("its turns were not journaled by this version"), with no call.
#[tokio::test]
async fn an_old_unjournaled_multi_turn_attempt_fails_in_words() {
    let (_dir, db) = fresh_db();
    am_store::testing::database_at_version(&db, 15).unwrap();
    let run = uuid::Uuid::now_v7().to_string();
    rusqlite::Connection::open(&db)
        .unwrap()
        .execute_batch(&format!(
            r#"
            INSERT INTO runs (id, workflow, origin, status, created_at, updated_at, config_hash)
              VALUES ('{run}', 'wf', 'manual', 'running', '2026-11-30T10:00:00.000Z', '2026-11-30T10:00:00.000Z', '{HASH}');
            INSERT INTO step_runs (id, run_id, step_key, seq, attempt, status, output, taint, updated_at)
              VALUES ('s1', '{run}', 'draft', 0, 1, 'queued', NULL, 0, '2026-11-30T10:00:00.000Z');
            INSERT INTO step_runs (id, run_id, step_key, seq, attempt, status, output, taint, updated_at)
              VALUES ('s2', '{run}', 'check', 1, 1, 'queued', NULL, 0, '2026-11-30T10:00:00.000Z');
            UPDATE step_runs SET status = 'running', started_at = '2026-11-30T10:00:01.000Z',
              updated_at = '2026-11-30T10:00:01.000Z' WHERE id = 's1';
            INSERT INTO model_calls (id, step_run_id, call_seq, status, settled, created_at, purpose, turn)
              VALUES ('c1', 's1', 1, 'settled', 1, '2026-11-30T10:00:02.000Z', 'turn', 1);
            INSERT INTO model_calls (id, step_run_id, call_seq, status, settled, created_at, purpose, turn)
              VALUES ('c2', 's1', 2, 'settled', 1, '2026-11-30T10:00:03.000Z', 'turn', 2);
            "#
        ))
        .unwrap();

    let brain = Brain::new().arc();
    let done = resumed(&db, &run, &two_step(brain.clone())).await;

    assert_eq!(done.outcome.status, "failed", "{:?}", done.outcome);
    let reason = done.outcome.reason.clone().unwrap_or_default();
    assert!(reason.contains("not journaled"), "{reason}");
    assert_eq!(brain.calls(), 0);
    assert_eq!(
        Reader::open(&db)
            .unwrap()
            .calls_for_run(&run)
            .unwrap()
            .len(),
        2
    );
}

// ------------------------------------------------------- Q5 condition (c)

/// Q5 condition (c) on the engine: a tool turn whose reply is over the
/// journal's entry limit is never journaled shortened: the step fails in
/// words that name the limit, no reply is stored and no row is written.
#[tokio::test]
async fn an_over_size_tool_turn_fails_the_step_in_words() {
    let (_dir, db) = fresh_db();
    let big = "x".repeat(am_store::JOURNAL_ENTRY_LIMIT + 1);
    let live = Live::new(
        &db,
        vec![Box::new(move |_, _| ChatOutcome {
            text: big.clone(),
            tool_calls: vec![ToolCall {
                id: "call-1".into(),
                name: "table_write".into(),
                arguments_json: the_insert().to_string(),
            }],
            usage: None,
            stop: StopReason::ToolUse,
            reasoning_chars: 0,
        })],
    );
    let plan = RunPlan {
        money: eur_money(),
        ..plan(vec![priced(writing(step("draft", live.clone())))])
    };
    let store = Store::open(&db).unwrap();

    let out = am_engine::run::run_plan(&store, owner(), "manual", &plan, CancellationToken::new())
        .await
        .unwrap();

    assert_eq!(out.status, "failed", "{out:?}");
    let reason = out.reason.unwrap_or_default();
    assert!(
        reason.contains("1048576") || reason.contains("1 MiB"),
        "names the limit: {reason}"
    );
    let j = journal(&db);
    let draft = j.attempt("draft", 1);
    assert!(
        Reader::open(&db)
            .unwrap()
            .turn_replies(&draft.id)
            .unwrap()
            .is_empty()
    );
    assert!(rows_of(&db, TABLE).is_empty());
    assert!(j.ledger.iter().all(|l| l.state == "settled"));
}
