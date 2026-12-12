//! Epic 3 story 14, a branch that fails (AD-8, AD-15, AD-19, AD-27, AD-40;
//! owner Q1: Retry through 3.4's Human-only path, re-checking config and
//! caps when pressed; matrix rows 6, 7 and 9 to 13; plan F6 to F12): the
//! fan-in follows `on_branch_failure` exactly: `fail` fails the run at
//! once, `continue` goes on at the quorum with the failed branch named
//! missing, `ask` waits until no branch runs and raises one Question that
//! only a person answers: Continue (the fan-in reads the finished
//! branches), Retry (new attempts of only the failed and cancelled
//! branches, once per fan-in attempt) or Fail.
//!
//! A branch fails when its model answers HTTP 400 (not transient) and it
//! has no fallback. The rig is `support/fanout.rs`. Paused tokio time;
//! FakeLlm only. Written before the run graph exists (tester, 2026-12-02).
#![forbid(unsafe_code)]

#[path = "support/mod.rs"]
mod support;

#[path = "support/fanout.rs"]
mod fanout;

use std::sync::Arc;
use std::time::Duration;

use am_domain::{InboxKind, LlmProvider, Part, QuestionChoice};
use am_engine::run::{
    BranchFailure, JoinWait, MissingReason, RunError, RunOutcome, RunPlan, continue_run,
};
use am_testkit::{FakeLlm, ScriptedTurn};
use fanout::*;
use support::*;
use tokio::time::Instant;
use tokio_util::sync::CancellationToken;

const LATE: Duration = Duration::from_secs(10);

async fn go_on(p: &Project, run: &str, plan: &RunPlan) -> Result<RunOutcome, RunError> {
    continue_run(&p.store, run, plan, CancellationToken::new()).await
}

/// A model that fails on its first call and answers `text` on the next.
fn fails_then(text: &str) -> Arc<FakeLlm> {
    Arc::new(FakeLlm::new(vec![failing_turn(), ScriptedTurn::text(text)]))
}

/// The `ask` run of rows 9 to 12: `seat-two` fails at once while
/// `seat-one` and `seat-three` answer [`LATE`]; `two` is its model.
fn asking(two: Arc<FakeLlm>, gather: Arc<dyn LlmProvider>) -> (RunPlan, [Arc<FakeLlm>; 2]) {
    let one = slow(&says(SEATS[0]), LATE);
    let three = slow(&says(SEATS[2]), LATE);
    let plan = fanout::three(
        [one.clone(), two, three.clone()],
        join_of(&SEATS, JoinWait::All, 3, BranchFailure::Ask),
        gather,
    );
    (plan, [one, three])
}

/// F6 (row 6): under `fail`, `seat-two` failing (after its chain) fails
/// the run at once, before the timeout: the other branches end
/// `cancelled_at_join`, the fan-in `failed` and never runs, and one Failure
/// item names `branch:seat-two`.
#[tokio::test(start_paused = true)]
async fn a_branch_failing_after_its_fallback_fails_the_run_under_fail() {
    let p = project();
    let gather = answers("never");
    let models: [Arc<dyn LlmProvider>; 3] = [hangs(), fails(), hangs()];
    let plan = fanout::three(models, all(&SEATS), gather.clone());
    let t0 = Instant::now();

    let outcome = run(&p, &plan).await;

    assert_eq!(outcome.status, "failed", "{outcome:?}");
    assert!(Instant::now() - t0 < TIMEOUT, "at once");
    assert_eq!(gather.calls(), 0);
    let j = journal(&p.db);
    assert_eq!(branch_row(&j, SEATS[1]).status, "failed");
    assert_eq!(branch_row(&j, SEATS[1]).ended_reason, None);
    for seat in [SEATS[0], SEATS[2]] {
        let b = branch_row(&j, seat);
        assert_eq!(b.status, "cancelled", "{seat}");
        assert_eq!(b.ended_reason.as_deref(), Some("cancelled_at_join"));
    }
    assert_eq!(gather_row(&j).status, "failed");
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
            .contains(&format!("branch:{}", SEATS[1])),
        "{}",
        failures[0].body.words()
    );
    // Review round 1, item 4 (manager decision on the red run): the branch
    // the failure cut is named "cancelled", never as failed.
    assert!(
        failures[0]
            .body
            .words()
            .contains(&format!("branch:{} (cancelled)", SEATS[0])),
        "{}",
        failures[0].body.words()
    );
    assert!(
        !failures[0]
            .body
            .words()
            .contains(&format!("branch:{} (failed)", SEATS[0]))
    );
    assert_eq!(j.runs[0].status, "failed");
    assert_nothing_open(&p.db, &outcome.run_id);
}

/// F7 (row 7): under `continue` with a quorum of 2, `seat-two` fails and
/// the other two succeed: the join is met at the quorum, the fan-in runs on
/// `branch:seat-one` and `branch:seat-three`, and lists `branch:seat-two`
/// missing, "failed"; the run succeeds.
#[tokio::test(start_paused = true)]
async fn a_branch_failing_continues_at_quorum_under_continue_and_is_named_missing() {
    let p = project();
    let spy = Spy::new(&p.db, answers(GATHERED));
    let models: [Arc<dyn LlmProvider>; 3] =
        [answers(&says(SEATS[0])), fails(), answers(&says(SEATS[2]))];
    let plan = fanout::three(
        models,
        join_of(&SEATS, JoinWait::Quorum, 2, BranchFailure::Continue),
        spy.clone(),
    );

    let outcome = run(&p, &plan).await;

    assert_eq!(outcome.status, "succeeded", "{outcome:?}");
    let j = journal(&p.db);
    let g = gather_row(&j);
    assert_eq!(
        branch_labels(&j, &g.id),
        vec![
            format!("branch:{}", SEATS[0]),
            format!("branch:{}", SEATS[2])
        ]
    );
    assert_eq!(
        missing_lines(&j, &g.id),
        vec![missing_line(SEATS[1], MissingReason::Failed)]
    );
    let parts = user_parts(&spy.requests()[0]);
    assert_eq!(
        trusted(&parts, &format!("branch:{}", SEATS[0])).text(),
        says(SEATS[0])
    );
    assert_eq!(
        trusted(&parts, &format!("branch:{}", SEATS[2])).text(),
        says(SEATS[2])
    );
    let instruction_texts: Vec<String> = parts
        .iter()
        .filter_map(|p| match p {
            Part::Instruction(i) => Some(i.text().to_string()),
            _ => None,
        })
        .collect();
    assert!(
        instruction_texts.contains(&missing_line(SEATS[1], MissingReason::Failed)),
        "the missing line is an instruction part: {instruction_texts:#?}"
    );
    assert!(
        j.items.iter().all(|i| i.kind != InboxKind::Failure),
        "{:#?}",
        j.items
    );
}

/// F8 (row 9): under `ask`, `seat-two` fails while the others still run:
/// the engine waits until no branch runs (both others succeed, neither is
/// cancelled), then raises the one Question naming `branch:seat-two`
/// "failed", with the three choices; the run waits.
#[tokio::test(start_paused = true)]
async fn a_branch_failing_raises_a_question_under_ask_once_no_branch_runs() {
    let p = project();
    let gather = answers("never");
    let (plan, [one, three]) = asking(fails(), gather.clone());
    let t0 = Instant::now();

    let outcome = run(&p, &plan).await;

    assert_eq!(outcome.status, "waiting_human", "{outcome:?}");
    assert!(
        Instant::now() - t0 >= LATE,
        "it waited for the running branches"
    );
    assert_eq!((one.calls(), three.calls(), gather.calls()), (1, 1, 0));
    let j = journal(&p.db);
    for seat in [SEATS[0], SEATS[2]] {
        let b = branch_row(&j, seat);
        assert_eq!(b.status, "succeeded", "{seat} was not cancelled");
        assert_eq!(b.ended_reason, None);
    }
    assert_eq!(branch_row(&j, SEATS[1]).status, "failed");
    let questions: Vec<_> = j
        .items
        .iter()
        .filter(|i| i.kind == InboxKind::Question)
        .collect();
    assert_eq!(questions.len(), 1, "{:#?}", j.items);
    assert_eq!(questions[0].choices, fan_in_choices());
    assert!(
        questions[0]
            .body
            .words()
            .contains(&format!("branch:{}", SEATS[1]))
    );
    assert!(questions[0].body.words().contains("failed"));
    assert!(
        !questions[0]
            .body
            .words()
            .contains(&format!("branch:{}", SEATS[0]))
    );
    assert_eq!(gather_row(&j).status, "waiting_human");
}

/// F9 (row 11; owner Q1): a person answers Retry and the engine applies it
/// (`continue_run`): attempt 2 of `seat-two` alone is queued and runs (its
/// model answers this time); `seat-one` and `seat-three` are never re-run
/// (one attempt each, one call each); the fan-in waited again with a new
/// deadline and then runs on all three outputs; the run succeeds.
#[tokio::test(start_paused = true)]
async fn retry_re_runs_only_the_failed_branch_and_never_a_succeeded_one() {
    let p = project();
    let two = fails_then(&says(SEATS[1]));
    let spy = Spy::new(&p.db, answers(GATHERED));
    let (plan, [one, three]) = asking(two.clone(), spy.clone());
    let waiting = run(&p, &plan).await;
    assert_eq!(waiting.status, "waiting_human", "{waiting:?}");
    let first_deadline = gather_row(&journal(&p.db)).join_deadline.clone();
    let item = waiting.item.clone().unwrap();

    answer(&p.store, &item, QuestionChoice::RetryBranches);
    let outcome = go_on(&p, &waiting.run_id, &plan).await.unwrap();

    assert_eq!(outcome.status, "succeeded", "{outcome:?}");
    let j = journal(&p.db);
    assert_eq!(branch_attempts(&j, SEATS[0]).len(), 1);
    assert_eq!(branch_attempts(&j, SEATS[2]).len(), 1);
    let retried = branch_attempts(&j, SEATS[1]);
    assert_eq!(retried.len(), 2, "{retried:#?}");
    assert_eq!(retried[0].status, "failed");
    assert_eq!(retried[1].status, "succeeded");
    assert_eq!((one.calls(), three.calls(), two.calls()), (1, 1, 2));
    let g = gather_row(&j);
    assert_eq!(g.attempt, 1, "the same fan-in attempt");
    assert_eq!(g.status, "succeeded");
    assert_ne!(g.join_deadline, first_deadline, "a new deadline on Retry");
    assert_eq!(
        branch_labels(&j, &g.id),
        SEATS
            .iter()
            .map(|s| format!("branch:{s}"))
            .collect::<Vec<_>>()
    );
    let inputs = j.inputs_of(&g.id);
    let from_two = inputs
        .iter()
        .find(|i| i.label == format!("branch:{}", SEATS[1]))
        .unwrap();
    assert_eq!(
        from_two.from_step_run.as_deref(),
        Some(retried[1].id.as_str())
    );
    assert_eq!(j.entries("join.retried").len(), 1);
    let item_row = j.items.iter().find(|i| i.id == item).unwrap();
    assert_eq!(item_row.choice, Some(QuestionChoice::RetryBranches));
}

/// F10 (row 10; DR-002): Continue: the fan-in goes `waiting_human →
/// running`, journals its start, inputs and prompt, and reads only the
/// succeeded branches, with `branch:seat-two` listed missing, "failed"; no
/// branch is re-run; the run succeeds.
#[tokio::test(start_paused = true)]
async fn continue_runs_the_fan_in_with_the_finished_branches_and_names_the_missing() {
    let p = project();
    let two = fails();
    let spy = Spy::new(&p.db, answers(GATHERED));
    let (plan, [one, three]) = asking(two.clone(), spy.clone());
    let waiting = run(&p, &plan).await;
    let item = waiting.item.clone().unwrap();

    answer(&p.store, &item, QuestionChoice::ContinueWithFinished);
    let outcome = go_on(&p, &waiting.run_id, &plan).await.unwrap();

    assert_eq!(outcome.status, "succeeded", "{outcome:?}");
    assert_eq!(
        (one.calls(), two.calls(), three.calls()),
        (1, 1, 1),
        "no branch re-runs"
    );
    let j = journal(&p.db);
    let g = gather_row(&j);
    assert_eq!(g.status, "succeeded");
    assert!(g.started_at.is_some(), "its start is journaled");
    assert_eq!(
        branch_labels(&j, &g.id),
        vec![
            format!("branch:{}", SEATS[0]),
            format!("branch:{}", SEATS[2])
        ]
    );
    assert_eq!(
        missing_lines(&j, &g.id),
        vec![missing_line(SEATS[1], MissingReason::Failed)]
    );
    assert_eq!(spy.requests().len(), 1);
    assert_eq!(branch_attempts(&j, SEATS[1]).len(), 1);
}

/// Story 4.21 (review round 2; AD-36 *Declared-table rows*, AD-10): a
/// fan-in that declares its own team's table and is started by Continue
/// (`running` with no start yet) is a fresh attempt, not a resumed one: it
/// lists and reads the table's current rows at its start, fenced, and is
/// tainted, never starting silently without them.
#[tokio::test(start_paused = true)]
async fn a_fan_in_started_by_continue_reads_its_declared_tables_rows() {
    let p = project();
    let filler = am_engine::run::StepPlan {
        limits: am_engine::run::Limits {
            iterations: 3,
            tool_calls: 3,
            ..am_engine::run::Limits::default()
        },
        ..writing(step(
            "fill",
            Arc::new(FakeLlm::new(vec![
                ScriptedTurn::text("recording").tool_call(
                    "table_write",
                    &insert(serde_json::json!({ "ref": "seeded" })).to_string(),
                ),
                ScriptedTurn::text("recorded"),
            ])),
        ))
    };
    let filled = run(&p, &plan(vec![filler])).await;
    assert_eq!(filled.status, "succeeded", "{filled:?}");
    let seeded = only_row(&p.db, TABLE);

    let two = fails();
    let (mut plan, _) = asking(two, answers(GATHERED));
    let gather = plan
        .steps
        .iter_mut()
        .find(|s| s.key == FAN_IN)
        .expect("the fan-in step");
    *gather = writing(gather.clone());
    let waiting = run(&p, &plan).await;
    let item = waiting.item.clone().unwrap();

    answer(&p.store, &item, QuestionChoice::ContinueWithFinished);
    let outcome = go_on(&p, &waiting.run_id, &plan).await.unwrap();

    assert_eq!(outcome.status, "succeeded", "{outcome:?}");
    let j = journal(&p.db);
    let g = gather_row(&j);
    let rows: Vec<String> = j
        .inputs_of(&g.id)
        .into_iter()
        .filter(|i| i.kind == "row")
        .map(|i| i.label)
        .collect();
    assert_eq!(
        rows,
        vec![format!("row:{TABLE}/{}@{}", seeded.row_id, seeded.version)],
        "the fan-in reads its table's row at its start"
    );
    assert_eq!(g.taint, am_domain::Taint::Tainted);
}

/// F11 (row 13): Fail: the fan-in and the run end `failed`; no branch and
/// no fan-in model call follows the answer.
#[tokio::test(start_paused = true)]
async fn fail_fails_the_run() {
    let p = project();
    let two = fails();
    let gather = answers("never");
    let (plan, [one, three]) = asking(two.clone(), gather.clone());
    let waiting = run(&p, &plan).await;
    let item = waiting.item.clone().unwrap();

    answer(&p.store, &item, QuestionChoice::FailRun);
    let outcome = go_on(&p, &waiting.run_id, &plan).await.unwrap();

    assert_eq!(outcome.status, "failed", "{outcome:?}");
    assert_eq!(
        (one.calls(), two.calls(), three.calls(), gather.calls()),
        (1, 1, 1, 0)
    );
    let j = journal(&p.db);
    assert_eq!(gather_row(&j).status, "failed");
    assert_eq!(j.runs[0].status, "failed");
    assert_eq!(branch_attempts(&j, SEATS[1]).len(), 1);
}

/// F12 (row 12; D8): a retried branch that fails again: no second Question
/// on that fan-in attempt; the policy acts as `fail`, with one Failure item
/// naming `branch:seat-two`; the run fails.
#[tokio::test(start_paused = true)]
async fn a_retried_branch_failing_again_fails_the_run_with_no_second_question() {
    let p = project();
    let two = Arc::new(FakeLlm::new(vec![failing_turn(), failing_turn()]));
    let gather = answers("never");
    let (plan, _) = asking(two.clone(), gather.clone());
    let waiting = run(&p, &plan).await;
    let item = waiting.item.clone().unwrap();

    answer(&p.store, &item, QuestionChoice::RetryBranches);
    let outcome = go_on(&p, &waiting.run_id, &plan).await.unwrap();

    assert_eq!(outcome.status, "failed", "{outcome:?}");
    assert_eq!(two.calls(), 2);
    assert_eq!(gather.calls(), 0);
    let j = journal(&p.db);
    let questions = j
        .items
        .iter()
        .filter(|i| i.kind == InboxKind::Question)
        .count();
    assert_eq!(questions, 1, "no second Question: {:#?}", j.items);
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
            .contains(&format!("branch:{}", SEATS[1]))
    );
    assert_eq!(gather_row(&j).status, "failed");
    assert_eq!(branch_attempts(&j, SEATS[1]).len(), 2);
    assert_eq!(branch_attempts(&j, SEATS[0]).len(), 1);
}

/// D8 (owner Q1's condition): Retry re-checks the config when pressed: a
/// plan from another snapshot is refused (`ConfigChanged`), nothing is
/// written, and the answer stays unapplied (the fan-in still waits, no
/// attempt 2 exists); the same plan then applies it.
#[tokio::test(start_paused = true)]
async fn a_retry_pressed_on_a_changed_config_is_refused_and_stays_unapplied() {
    let p = project();
    let two = fails_then(&says(SEATS[1]));
    let (plan, _) = asking(two.clone(), answers(GATHERED));
    let waiting = run(&p, &plan).await;
    let item = waiting.item.clone().unwrap();
    answer(&p.store, &item, QuestionChoice::RetryBranches);
    let before = journal(&p.db);
    let changed = RunPlan {
        config_hash: "f".repeat(64),
        ..plan.clone()
    };

    let refused = go_on(&p, &waiting.run_id, &changed).await;

    assert!(
        matches!(refused, Err(RunError::ConfigChanged { .. })),
        "{refused:?}"
    );
    let after = journal(&p.db);
    assert_eq!(after.shape(), before.shape(), "nothing written");
    assert_eq!(gather_row(&after).status, "waiting_human");
    assert_eq!(branch_attempts(&after, SEATS[1]).len(), 1);
    assert_eq!(two.calls(), 1);

    let outcome = go_on(&p, &waiting.run_id, &plan).await.unwrap();
    assert_eq!(outcome.status, "succeeded", "{outcome:?}");
}

// ------------------------------------------------------------ review round 1
//
// Manager triage 2026-12-02, items 4 and 6 (the plan's "Round 1"): written
// before the fixes and seen failing (the plan's "Round 1 red run").

/// The one Failure item of the run in `j`.
fn the_failure(j: &Journal) -> am_store::InboxItemRow {
    let failures: Vec<_> = j
        .items
        .iter()
        .filter(|i| i.kind == InboxKind::Failure)
        .cloned()
        .collect();
    assert_eq!(failures.len(), 1, "{:#?}", j.items);
    failures[0].clone()
}

/// Item 4 (AD-27, owner Q3; matrix rows 6 and 8): a join that fails names
/// every branch it did not get, each with what happened to it: under
/// `fail`, `seat-two` failed and the two branches the failure cut are
/// listed "cancelled"; under `continue` with a quorum of 2 that can no
/// longer be met, the two failed branches are listed "failed" and the one
/// still running when the join failed is listed "cancelled".
#[tokio::test(start_paused = true)]
async fn a_failed_join_names_each_branch_it_cancelled_as_cancelled_in_its_failure_item() {
    let p = project();
    let models: [Arc<dyn LlmProvider>; 3] = [hangs(), fails(), hangs()];
    let plan = fanout::three(models, all(&SEATS), answers("never"));

    let outcome = run(&p, &plan).await;

    assert_eq!(outcome.status, "failed", "{outcome:?}");
    let body = the_failure(&journal(&p.db)).body.words().to_string();
    assert!(
        body.contains(&format!("branch:{} (failed)", SEATS[1])),
        "{body}"
    );
    for seat in [SEATS[0], SEATS[2]] {
        assert!(
            body.contains(&format!("branch:{seat} (cancelled)")),
            "{seat} is named cancelled: {body}"
        );
    }

    let p = project();
    let models: [Arc<dyn LlmProvider>; 3] = [fails(), fails(), hangs()];
    let plan = fanout::three(
        models,
        join_of(&SEATS, JoinWait::Quorum, 2, BranchFailure::Continue),
        answers("never"),
    );

    let outcome = run(&p, &plan).await;

    assert_eq!(outcome.status, "failed", "{outcome:?}");
    let body = the_failure(&journal(&p.db)).body.words().to_string();
    for seat in [SEATS[0], SEATS[1]] {
        assert!(
            body.contains(&format!("branch:{seat} (failed)")),
            "{seat}: {body}"
        );
    }
    assert!(
        body.contains(&format!("branch:{} (cancelled)", SEATS[2])),
        "{body}"
    );
}

/// Item 4 (AD-27, owner Q3 selection; matrix rows 5, 11 and 2): the reason
/// on a missing-branch line comes from what the journal recorded, not from
/// whether the fan-in asked before. Quorum 2 under `ask`: `seat-one`
/// succeeds, `seat-two` fails, `seat-three` hangs past the deadline and is
/// cut (timed out, the Question names it so). After a person's Retry,
/// `seat-two` succeeds and the join is met at the quorum, cutting
/// `seat-three`'s attempt 2: the fan-in's line for it says "cancelled at
/// quorum".
#[tokio::test(start_paused = true)]
async fn after_a_retry_a_branch_cut_at_the_quorum_is_named_cancelled_at_quorum() {
    // Round 2 (setup only): the writer's clock follows tokio's paused
    // clock, as in F3, so the join timeout passes on paused time.
    let (base, start) = (jiff::Timestamp::now(), Instant::now());
    let rt = tokio::runtime::Handle::current();
    am_store::testing::set_writer_clock(Some(Box::new(move || {
        let _in = rt.enter();
        base + jiff::SignedDuration::try_from(Instant::now() - start).unwrap()
    })));
    let p = project();
    let three = hangs();
    let spy = Spy::new(&p.db, answers(GATHERED));
    let models: [Arc<dyn LlmProvider>; 3] = [
        answers(&says(SEATS[0])),
        fails_then(&says(SEATS[1])),
        three.clone(),
    ];
    let plan = fanout::three(
        models,
        join_of(&SEATS, JoinWait::Quorum, 2, BranchFailure::Ask),
        spy.clone(),
    );
    let waiting = run(&p, &plan).await;
    assert_eq!(waiting.status, "waiting_human", "{waiting:?}");
    let item = waiting.item.clone().unwrap();
    let asked = journal(&p.db)
        .items
        .iter()
        .find(|i| i.id == item)
        .unwrap()
        .body
        .words()
        .to_string();
    assert!(
        asked.contains(&format!("branch:{} (timed out)", SEATS[2])),
        "{asked}"
    );

    answer(&p.store, &item, QuestionChoice::RetryBranches);
    let outcome = go_on(&p, &waiting.run_id, &plan).await.unwrap();

    assert_eq!(outcome.status, "succeeded", "{outcome:?}");
    let j = journal(&p.db);
    assert_eq!(branch_attempts(&j, SEATS[2]).len(), 2);
    assert_eq!(three.calls(), 2);
    let g = gather_row(&j);
    assert_eq!(
        branch_labels(&j, &g.id),
        vec![
            format!("branch:{}", SEATS[0]),
            format!("branch:{}", SEATS[1])
        ]
    );
    assert_eq!(
        missing_lines(&j, &g.id),
        vec![missing_line(SEATS[2], MissingReason::CancelledAtQuorum)]
    );
}

/// Item 6 (D18, AD-16): no branch runs on another seat's plan. A Retry
/// pressed with a plan whose fan-out names other seats than the journal's
/// branches (same count, same snapshot hash) is refused before anything is
/// written: no new attempt, the fan-in still waits on its Question, the
/// answer unapplied, no model called.
#[tokio::test(start_paused = true)]
async fn a_plan_whose_branch_seats_differ_from_the_journal_is_refused_with_nothing_written() {
    let p = project();
    let two = fails_then(&says(SEATS[1]));
    let (plan, [one, three]) = asking(two.clone(), answers(GATHERED));
    let waiting = run(&p, &plan).await;
    assert_eq!(waiting.status, "waiting_human", "{waiting:?}");
    let item = waiting.item.clone().unwrap();
    answer(&p.store, &item, QuestionChoice::RetryBranches);
    let before = journal(&p.db);
    let mut other = plan.clone();
    other.fan_outs[0].branches[2].seat = "seat-four".into();

    let refused = go_on(&p, &waiting.run_id, &other).await;

    assert!(refused.is_err(), "{refused:?}");
    let after = journal(&p.db);
    assert_eq!(after.shape(), before.shape(), "nothing written");
    assert!(after.entries("join.retried").is_empty(), "not applied");
    assert_eq!(gather_row(&after).status, "waiting_human");
    assert_eq!(branch_attempts(&after, SEATS[1]).len(), 1);
    assert_eq!((one.calls(), two.calls(), three.calls()), (1, 1, 1));
}

// ------------------------------------------------------------ review round 2 (item 1)
//
// Manager triage 2026-12-02, round 2 (the plan's "Round 2"): written
// before the fix and seen failing (the plan's "Round 2 red run").

/// A join timeout short in real time, so the writer's clock (the wall
/// clock) reaches the deadline soon after tokio's paused clock does.
const SHORT: Duration = Duration::from_millis(300);

/// Round 2, item 1 (one clock for the join deadline; owner Q1, D8, row
/// 12): after a person's Retry the retried branch hangs past the join's
/// timeout. The writer set the Retry's deadline from its own clock, and
/// the engine waits for that deadline: the run ends cleanly by the policy
/// (`ask` acts as `fail` after a Retry): the retried attempt is cut
/// `cancelled_at_join`, the fan-in fails and never runs, there is one
/// Question and one Failure item naming `branch:seat-two` "timed out",
/// and no call is left open.
#[tokio::test(start_paused = true)]
async fn after_a_retry_the_retried_branch_timing_out_ends_the_run_cleanly() {
    let p = project();
    let two = Arc::new(FakeLlm::new(vec![failing_turn(), ScriptedTurn::hang()]));
    let gather = answers("never");
    let plan = fanout::three(
        [
            answers(&says(SEATS[0])),
            two.clone(),
            answers(&says(SEATS[2])),
        ],
        am_engine::run::JoinPlan {
            timeout: SHORT,
            ..join_of(&SEATS, JoinWait::All, 3, BranchFailure::Ask)
        },
        gather.clone(),
    );
    let waiting = run(&p, &plan).await;
    assert_eq!(waiting.status, "waiting_human", "{waiting:?}");
    let item = waiting.item.clone().unwrap();
    answer(&p.store, &item, QuestionChoice::RetryBranches);

    let outcome = go_on(&p, &waiting.run_id, &plan)
        .await
        .expect("the run goes on after the Retry and ends by its timeout");

    assert_eq!(outcome.status, "failed", "{outcome:?}");
    assert_eq!(two.calls(), 2, "the retried attempt made its call");
    assert_eq!(gather.calls(), 0, "the fan-in never runs");
    let j = journal(&p.db);
    let retried = branch_attempts(&j, SEATS[1]);
    assert_eq!(retried.len(), 2, "{retried:#?}");
    assert_eq!(retried[1].status, "cancelled");
    assert_eq!(
        retried[1].ended_reason.as_deref(),
        Some("cancelled_at_join")
    );
    let g = gather_row(&j);
    assert_eq!(g.status, "failed");
    assert_eq!(g.started_at, None);
    assert_eq!(j.runs[0].status, "failed");
    let questions = j
        .items
        .iter()
        .filter(|i| i.kind == InboxKind::Question)
        .count();
    assert_eq!(questions, 1, "no second Question: {:#?}", j.items);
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
            .contains(&format!("branch:{}", SEATS[1]))
            && failures[0].body.words().contains("timed out"),
        "{}",
        failures[0].body.words()
    );
    assert_nothing_open(&p.db, &outcome.run_id);
}
