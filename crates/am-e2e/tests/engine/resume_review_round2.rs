//! Epic 3 story 9, review round 2 (manager's triage, 2026-12-01): the
//! defects two reviews found in crash resume, one failing test each, on
//! the engine in process (kills as in `resume_attempt.rs`: the commit probe
//! panics right after a commit, or the run is aborted while its call hangs;
//! the journal is what a kill -9 leaves) and, for R11, at `agentic status`.
//! The real child-process kills of R1 are in `resume_kill_transitions.rs`
//! (`killed_twice_in_one_turn_fails_the_step_in_words`), the CLI's in am-app's
//! `resume_cli.rs`, and the seam guard's in xtask's `seam_guard.rs`.
//!
//! - R1: Q2's "re-sent once" holds per turn: a second lost try of the same
//!   turn is not sent again, and the step fails in words; the live time a
//!   call ran before the kill counts against the wall clock.
//! - R2: resume is a person's act below the CLI: `resume_run` takes the
//!   `Actor` and refuses any but `Actor::Human`; the record and the
//!   re-send's audit name the person.
//! - R3: an `issued` `table_write` left for its redo is closed `failed` when
//!   the resumed step fails before redoing it.
//! - R4: a second resume does not count the first resume's down-time.
//! - R5: rows a step read at its start are rebuilt from the journaled
//!   after-image (`step_inputs.from_row`), not the live row, taint kept.
//! - R6: a rebuilt untrusted tool result keeps its label and content kind.
//! - R7: the record names only calls lost to the restart.
//! - R9: where a resume goes on comes from `try_kind` and `left_reason`,
//!   never from the words; a switch killed before its audit leaves exactly
//!   one `model.fallback_used` entry.
//! - R10: `redo_write` respects the attempt's wall clock.
//! - R11: the resume line never shows 0 in the company currency while the
//!   USD amount is above zero.
//!
//! The wall-clock tests (R1, R4, R10) use real time, scaled down as row 16
//! does: the store stamps the journal with the system clock (a `FakeClock`
//! reaches only the plan's prompt dates), so the clock that advances is
//! the real one, with margins of several hundred milliseconds.
//!
//! The API change R2 pins (tester, 2026-12-01):
//!
//! ```text
//! am_engine::resume::resume_run(store, run_id, plan, cancel, by: Actor)
//!     -> Result<Resumed, RunError>      // refuses any `by` but Actor::Human
//! am_engine::resume::resume_run_probed(store, run_id, plan, cancel, by: Actor,
//!     tools, probe) -> Result<Resumed, RunError>
//! ```
//!
//! No network, no real model. Written before the fixes.
#![forbid(unsafe_code)]

#[path = "support/mod.rs"]
mod support;

#[path = "support/resume.rs"]
mod resume_rig;

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use am_domain::{
    Actor, BoxFuture, CancelSignal, InboxKind, Taint, ToolCall, ToolRunner, UntrustedContent,
    UntrustedData,
};
use am_engine::run::{CommitProbe, Limits, ModelLink, RunPlan, StepPlan};
use am_store::{Reader, Store, WriteCommand};
use am_testkit::{FakeLlm, FixtureTool, ScriptedTurn};
use resume_rig::*;
use serde_json::json;
use support::*;
use tokio_util::sync::CancellationToken;

fn fresh_db() -> (tempfile::TempDir, PathBuf) {
    let dir = tempfile::tempdir().unwrap();
    let db = dir.path().join("state.db");
    (dir, db)
}

/// `draft` offered the fixture tool (no table) with `limits`, then
/// `check`; both priced, in EUR.
fn reading_plan(brain: Arc<Brain>, limits: Limits) -> RunPlan {
    RunPlan {
        money: eur_money(),
        ..plan(vec![
            StepPlan {
                grants: [FixtureTool::NAME.to_string()].into_iter().collect(),
                limits,
                ..priced(step("draft", brain.clone()))
            },
            priced(step("check", brain)),
        ])
    }
}

fn wall_clock(d: Duration) -> Limits {
    Limits {
        wall_clock: d,
        ..Limits::default()
    }
}

/// The Failure items of the journal.
fn failures(db: &Path) -> Vec<am_store::InboxItemRow> {
    journal(db)
        .items
        .into_iter()
        .filter(|i| i.kind == InboxKind::Failure)
        .collect()
}

// ------------------------------------------------------------ R1

/// R1 (Q2 per turn): killed while `draft`'s turn 2 is in flight, resumed,
/// and killed again while that re-send is in flight: the third start (a
/// resume) does not send turn 2 a third time. The step fails in words with
/// a Failure item and no call; each lost try is settled once at its
/// reservation and named by one record.
#[tokio::test]
async fn a_second_lost_try_of_the_same_turn_is_not_sent_again() {
    let (_dir, db) = fresh_db();
    let first = Brain::new().hang_before(2).arc();
    let run = kill_in_call(&db, &two_step(first.clone()), &first).await;
    let resend = Brain::new().hang_before(1).arc();
    kill_resume_in_call(
        &db,
        &run,
        &two_step(resend.clone()),
        &resend,
        None,
        Duration::ZERO,
    )
    .await;
    let lost_turns: Vec<Option<i64>> = journal(&db)
        .calls
        .iter()
        .filter(|c| !c.settled || c.status == "lost")
        .map(|c| c.turn)
        .collect();
    assert_eq!(lost_turns, vec![Some(2), Some(2)], "two tries of turn 2");

    let brain = Brain::new().arc();
    let done = resumed(&db, &run, &two_step(brain.clone())).await;

    assert_eq!(done.outcome.status, "failed", "{:?}", done.outcome);
    assert_eq!(brain.calls(), 0, "turn 2 is not sent a third time");
    let reason = done.outcome.reason.clone().unwrap_or_default();
    assert!(!reason.is_empty(), "the step fails in words");
    assert_eq!(failures(&db).len(), 1, "{:#?}", journal(&db).items);
    assert_eq!(journal(&db).attempt("draft", 1).status, "failed");
    let records = Reader::open(&db).unwrap().resumes(&run).unwrap();
    let named: Vec<String> = records.iter().flat_map(|r| r.lost.clone()).collect();
    assert_eq!(named.len(), 2, "each lost try named once: {records:#?}");
    assert_ledger_reconciles(&db, &run);
}

// R1's live-time half (the time a call ran before the kill counted against
// the wall clock) was rejected by the manager's triage (2026-12-01; DR-242),
// and its test removed.

// ------------------------------------------------------------ R2

/// The person who runs `agentic resume` (a name no other actor carries).
fn person() -> Actor {
    Actor::Human {
        person: "pat-resumer".into(),
        hat: "Owner".into(),
    }
}

/// R2: resume is a person's act below the CLI: `resume_run` refuses any
/// actor but a person (a system component, the engine, the Assistant, a
/// seat), in words, writing nothing and sending nothing.
#[tokio::test]
async fn resume_is_refused_to_anyone_but_a_person() {
    let (_dir, db) = fresh_db();
    let first = Brain::new().hang_before(2).arc();
    let run = kill_in_call(&db, &two_step(first.clone()), &first).await;
    let before = journal(&db);

    for by in [
        Actor::System {
            component: "resume".into(),
        },
        engine(),
        Actor::Assistant {
            proposal: uuid::Uuid::now_v7(),
        },
        Actor::Seat {
            seat: "seat-draft".into(),
            run: uuid::Uuid::parse_str(&run).unwrap(),
            step: "draft".into(),
        },
    ] {
        let brain = Brain::new().arc();
        let store = Store::open(&db).unwrap();
        let refused = am_engine::resume::resume_run(
            &store,
            &run,
            &two_step(brain.clone()),
            CancellationToken::new(),
            by.clone(),
        )
        .await;

        let words = match refused {
            Err(e) => e.to_string(),
            Ok(done) => panic!("{by:?} resumed the run: {done:?}"),
        };
        assert!(!words.is_empty(), "{by:?}: refused in words");
        assert_eq!(brain.calls(), 0, "{by:?}: nothing sent");
        let after = journal(&db);
        assert_eq!(after.calls, before.calls, "{by:?}: no call marked or made");
        assert_eq!(after.steps, before.steps, "{by:?}");
        assert!(
            Reader::open(&db).unwrap().resumes(&run).unwrap().is_empty(),
            "{by:?}: no record"
        );
    }
}

/// R2: a person's resume is named, by identity, in its record's audit
/// entry (`run.resumed`) and in the re-send's reservation entry.
#[tokio::test]
async fn the_record_and_the_resend_name_the_person() {
    let (_dir, db) = fresh_db();
    let first = Brain::new().hang_before(2).arc();
    let run = kill_in_call(&db, &two_step(first.clone()), &first).await;
    let lost = journal(&db).calls.into_iter().find(|c| !c.settled).unwrap();

    let store = Store::open(&db).unwrap();
    let done = am_engine::resume::resume_run(
        &store,
        &run,
        &two_step(Brain::new().arc()),
        CancellationToken::new(),
        person(),
    )
    .await
    .unwrap();

    assert_eq!(done.outcome.status, "succeeded", "{:?}", done.outcome);
    let j = journal(&db);
    let resumed_entries = j.entries("run.resumed");
    assert_eq!(resumed_entries.len(), 1, "{resumed_entries:#?}");
    assert!(
        resumed_entries[0].to_string().contains("pat-resumer"),
        "the record names the person: {}",
        resumed_entries[0]
    );
    let resend = j
        .calls
        .iter()
        .find(|c| {
            c.step_run_id == lost.step_run_id && c.turn == lost.turn && c.call_seq > lost.call_seq
        })
        .expect("the re-send");
    let reserved: Vec<&serde_json::Value> = j
        .audit
        .iter()
        .filter(|e| {
            e["target"] == resend.id.as_str()
                && e["action"].as_str().is_some_and(|a| a.contains("reserved"))
        })
        .collect();
    assert_eq!(reserved.len(), 1, "{:#?}", j.audit);
    assert!(
        reserved[0].to_string().contains("pat-resumer"),
        "the re-send names the person: {}",
        reserved[0]
    );
}

// ------------------------------------------------------------ R3

/// R3 (AD-8): killed with `table_write` issued (its row never committed),
/// then resumed where the step fails before the redo (here the prompt
/// check: the draft's instruction differs on the same pinned hash): the
/// issued call is closed `failed`, no row is written, and no finished run
/// keeps an issued tool call.
#[tokio::test]
async fn an_issued_table_write_is_closed_failed_when_the_resumed_step_fails_first() {
    let (_dir, db) = fresh_db();
    let run = kill_when(&db, &two_step(Brain::new().arc()), None, |r| {
        tools_of_step(r, "draft")
            .iter()
            .any(|t| t.status == "issued")
    })
    .await;
    let brain = Brain::new().arc();
    let mut changed = two_step(brain.clone());
    changed.steps[0].instruction = am_domain::Instruction::authored("Do something else.");

    let done = resumed(&db, &run, &changed).await;

    assert_eq!(done.outcome.status, "failed", "{:?}", done.outcome);
    assert_eq!(brain.calls(), 0);
    assert!(rows_of(&db, TABLE).is_empty(), "no row was written");
    let j = journal(&db);
    let tools = j.tool_calls_of(&j.attempt("draft", 1).id);
    assert_eq!(tools.len(), 1, "{tools:#?}");
    assert_eq!(tools[0].status, "failed", "closed, never left issued");
    let reader = Reader::open(&db).unwrap();
    assert!(reader.run(&run).unwrap().unwrap().finished_at.is_some());
    for s in reader.steps(&run).unwrap() {
        for t in reader.tool_calls(&s.id).unwrap() {
            assert_ne!(
                t.status, "issued",
                "a finished run keeps no issued call: {t:?}"
            );
        }
    }
}

// ------------------------------------------------------------ R4

/// R4 (Q4 across two resumes): a 3 s cap; the attempt ran about 0.5 s
/// before kill 1, was down 3.5 s, ran about 0.5 s more after resume 1 and
/// was killed again. Resume 2 counts about 1 s used, not the 4.5 s from
/// its start to its last write (the first down-time is not counted
/// twice): a call that hangs fails at the cap with about 2 s left. Story
/// 3.12: on paused time, with the journal stamped from the same clock, so
/// load cannot move it.
#[tokio::test(start_paused = true)]
async fn a_second_resume_does_not_count_the_first_resumes_down_time() {
    writer_clock_on_paused_time();
    let (_dir, db) = fresh_db();
    let cap = wall_clock(Duration::from_secs(3));
    let half = Duration::from_millis(500);
    let first = Brain::new()
        .tool(FixtureTool::NAME)
        .tool_turns(3)
        .delay(half)
        .hang_before(2)
        .arc();
    let run = kill_in_call_with(
        &db,
        &reading_plan(first.clone(), cap),
        &first,
        Some(FixtureTool::searching()),
    )
    .await;
    tokio::time::sleep(Duration::from_millis(3_500)).await;
    // Resume 1: turn 2 is sent again and served after 0.5 s; turn 3 hangs.
    let second = Brain::new()
        .tool(FixtureTool::NAME)
        .tool_turns(3)
        .delay(half)
        .hang_before(2)
        .arc();
    kill_resume_in_call(
        &db,
        &run,
        &reading_plan(second.clone(), cap),
        &second,
        Some(FixtureTool::searching()),
        Duration::ZERO,
    )
    .await;
    assert_eq!(
        second.calls(),
        2,
        "resume 1 served turn 2, then turn 3 hung"
    );

    let hanging = Brain::new()
        .tool(FixtureTool::NAME)
        .tool_turns(3)
        .hang_before(1)
        .arc();
    let started = tokio::time::Instant::now();
    let done = resume_with(
        &db,
        &run,
        &reading_plan(hanging, cap),
        FixtureTool::searching(),
    )
    .await
    .unwrap();
    let took = started.elapsed();

    assert_eq!(done.outcome.status, "failed", "{:?}", done.outcome);
    assert!(
        took >= Duration::from_millis(1_990) && took <= Duration::from_millis(2_050),
        "about 2 s were left (3 s cap, about 1 s used over two lives): {took:?}"
    );
    let failure = failures(&db);
    assert!(
        failure
            .iter()
            .any(|f| f.body.words().contains("wall_clock")),
        "{failure:#?}"
    );
}

// ------------------------------------------------------------ R5

const SEED_TITLE: &str = "seed-title-r5-6b1f";
const DRAFTED_TITLE: &str = "drafted-title-r5";
const MOVED_TITLE: &str = "moved-by-another-run-r5";

/// `draft` reads row `row` at its start and updates it with `table_write`
/// on turn 1, then answers on turn 2 (a [`Live`] model on `db`).
fn read_and_update(db: &Path, row: &str, turns: Vec<Turn>) -> RunPlan {
    plan(vec![reading(
        writing(step("draft", Live::new(db, turns))),
        &[row],
    )])
}

fn update_turn(row: &str, title: &'static str) -> Turn {
    let row = row.to_string();
    write_with(move |reader| {
        update(
            &row,
            newest_version(reader, TABLE),
            json!({ "title": title }),
        )
    })
}

/// The run of workflow `workflow` in `db`.
fn run_of(reader: &Reader, workflow: &str) -> Option<am_store::RunRow> {
    reader
        .runs()
        .unwrap()
        .into_iter()
        .find(|r| r.workflow == workflow)
}

/// Runs `plan` on `db` and kills it right after the commit that leaves the
/// update of `draft`'s turn 1 committed, before turn 2 is reserved.
async fn killed_after_the_update(db: &Path, plan: &RunPlan) -> String {
    let probe_db = db.to_path_buf();
    let probe: CommitProbe = Arc::new(move |_n: u64| {
        let reader = Reader::open(&probe_db).unwrap();
        let Some(run) = run_of(&reader, &plan_workflow()) else {
            return;
        };
        let Some(draft) = reader.steps(&run.id).unwrap().into_iter().next() else {
            return;
        };
        let wrote = reader
            .tool_calls(&draft.id)
            .unwrap()
            .iter()
            .any(|t| t.status == "succeeded");
        if wrote && reader.calls_for_step(&draft.id).unwrap().len() == 1 {
            panic!("{KILLED}");
        }
    });
    let db_path = db.to_path_buf();
    let plan = plan.clone();
    let local = tokio::task::LocalSet::new();
    let ended = local
        .run_until(async move {
            tokio::task::spawn_local(async move {
                let store = Store::open(&db_path).unwrap();
                am_engine::run::run_plan_probed(
                    &store,
                    owner(),
                    "manual",
                    &plan,
                    CancellationToken::new(),
                    None,
                    probe,
                )
                .await
                .map(|o| o.status)
            })
            .await
        })
        .await;
    assert!(
        matches!(&ended, Err(e) if e.is_panic()),
        "the run never reached the hold: {ended:?}"
    );
    run_of(&Reader::open(db).unwrap(), &plan_workflow())
        .unwrap()
        .id
}

fn plan_workflow() -> String {
    plan(vec![]).workflow
}

/// R5 (AD-8, AD-10, AD-43): `draft` read row R at its start and updated R
/// with `table_write` before the kill. Resume rebuilds its inputs from the
/// journaled after-image (`step_inputs.from_row`), not the live row (now
/// the run's own version 2): the prompt check passes, turn 2 is sent once,
/// the row's part is fenced with the image it had at the start, and the
/// attempt stays tainted (the row was tainted). The same when another run
/// moved R again while this one was dead.
#[tokio::test]
async fn rows_read_at_start_are_rebuilt_from_the_journaled_after_image() {
    for moved in [false, true] {
        let (_dir, db) = fresh_db();
        let row = {
            let store = Store::open(&db).unwrap();
            let llm = Arc::new(FakeLlm::new(vec![
                ScriptedTurn::text("recording").tool_call(
                    "table_write",
                    &insert(json!({ "ref": "r-5", "title": SEED_TITLE })).to_string(),
                ),
                ScriptedTurn::text("recorded"),
            ]));
            let seed = RunPlan {
                workflow: "seed".into(),
                ..plan(vec![poisoned(writing(step("collect", llm)))])
            };
            let out = am_engine::run::run_plan(
                &store,
                owner(),
                "manual",
                &seed,
                CancellationToken::new(),
            )
            .await
            .unwrap();
            assert_eq!(out.status, "succeeded", "{out:?}");
            only_row(&db, TABLE).row_id
        };
        let run = killed_after_the_update(
            &db,
            &read_and_update(
                &db,
                &row,
                vec![update_turn(&row, DRAFTED_TITLE), say("done")],
            ),
        )
        .await;
        assert_eq!(only_row(&db, TABLE).version, 2, "the run's own update");
        let tainted_before = journal(&db).attempt("draft", 1).taint;
        assert_eq!(tainted_before, Taint::Tainted, "a tainted row was read");
        if moved {
            let store = Store::open(&db).unwrap();
            let mover = RunPlan {
                workflow: "other".into(),
                ..plan(vec![writing(step(
                    "move",
                    Live::new(&db, vec![update_turn(&row, MOVED_TITLE), say("moved")]),
                ))])
            };
            let out = am_engine::run::run_plan(
                &store,
                owner(),
                "manual",
                &mover,
                CancellationToken::new(),
            )
            .await
            .unwrap();
            assert_eq!(out.status, "succeeded", "{out:?}");
            assert_eq!(only_row(&db, TABLE).version, 3);
        }

        let resumed_plan = read_and_update(&db, &row, vec![say("done")]);
        let store = Store::open(&db).unwrap();
        let done = am_engine::resume::resume_run(
            &store,
            &run,
            &resumed_plan,
            CancellationToken::new(),
            owner(),
        )
        .await
        .unwrap_or_else(|e| panic!("moved {moved}: {e}"));

        assert_eq!(
            done.outcome.status, "succeeded",
            "moved {moved}: {:?}",
            done.outcome
        );
        let j = journal(&db);
        let draft = Reader::open(&db)
            .unwrap()
            .steps(&run)
            .unwrap()
            .into_iter()
            .find(|s| s.step_key == "draft")
            .unwrap();
        assert_eq!(draft.taint, Taint::Tainted, "moved {moved}: taint kept");
        let calls = j.calls_of(&draft.id);
        assert_eq!(calls.len(), 2, "moved {moved}: turn 2 once: {calls:#?}");
    }
}

// ------------------------------------------------------------ R6

const LABELLED: &str = "labelled_read";
const LABEL: &str = "web:labelled.example/page";
const LABELLED_TEXT: &str = "The labelled tool read this text.";

/// A read-class tool whose result has a label of its own (not
/// `tool:<id>`), as a fetch or search result has.
struct LabelledTool;

impl ToolRunner for LabelledTool {
    fn manifests(&self) -> Vec<am_domain::tool_manifest::ToolManifest> {
        vec![am_domain::tool_manifest::ToolManifest {
            id: LABELLED.to_string(),
            class: am_domain::tool_manifest::ActionClass::Read,
            network: am_domain::tool_manifest::NetworkNeed::None,
            max_uses_per_step: 100,
        }]
    }

    fn run(
        &self,
        _call: ToolCall,
        _cancel: Arc<dyn CancelSignal>,
    ) -> BoxFuture<Result<UntrustedData, String>> {
        Box::pin(async move { Ok(UntrustedData::text(LABEL, LABELLED_TEXT)) })
    }
}

/// R6 (AD-10, AD-27): killed after the labelled tool's result was
/// journaled, before turn 2: the resumed request carries that result with
/// the label (and content kind) it had the first time, not `tool:<id>`.
#[tokio::test]
async fn a_rebuilt_tool_result_keeps_its_label_and_kind() {
    let (_dir, db) = fresh_db();
    let labelled_plan = |b: Arc<Brain>| RunPlan {
        money: eur_money(),
        ..plan(vec![StepPlan {
            grants: [LABELLED.to_string()].into_iter().collect(),
            ..priced(step("draft", b))
        }])
    };
    let run = kill_when(
        &db,
        &labelled_plan(Brain::new().tool(LABELLED).arc()),
        Some(Arc::new(LabelledTool)),
        |r| {
            calls_of_step(r, "draft").len() == 1
                && tools_of_step(r, "draft")
                    .iter()
                    .any(|t| t.status == "succeeded")
        },
    )
    .await;

    let brain = Brain::new().tool(LABELLED).arc();
    let done = resume_with(
        &db,
        &run,
        &labelled_plan(brain.clone()),
        Arc::new(LabelledTool),
    )
    .await
    .unwrap();

    assert_eq!(done.outcome.status, "succeeded", "{:?}", done.outcome);
    let sent = tool_results(&brain.requests()[0]);
    assert_eq!(sent.len(), 1, "{:#?}", brain.requests()[0]);
    assert_eq!(sent[0].1.label(), LABEL, "the label it had the first time");
    assert!(
        matches!(sent[0].1.content(), UntrustedContent::Text(t) if t == LABELLED_TEXT),
        "{:?}",
        sent[0].1
    );
}

// ------------------------------------------------------------ R7

/// R7: a call an earlier store-error cleanup marked lost (story 3.7, owner
/// Q14: `MarkLost` as `System(engine)`; the process then died before the
/// step and run were finished) was not lost to the restart: the record
/// names no call and the resume reports none.
#[tokio::test]
async fn the_record_names_only_calls_lost_to_the_restart() {
    let (_dir, db) = fresh_db();
    let first = Brain::new().hang_before(1).arc();
    let run = kill_in_call(&db, &two_step(first.clone()), &first).await;
    let open = journal(&db).calls.into_iter().find(|c| !c.settled).unwrap();
    Store::open(&db)
        .unwrap()
        .writer()
        .exec(
            engine(),
            WriteCommand::MarkLost {
                call_id: open.id.clone(),
                left: None,
            },
        )
        .unwrap();

    let done = resumed(&db, &run, &two_step(Brain::new().arc())).await;

    assert!(
        done.lost.is_empty(),
        "nothing lost to the restart: {:?}",
        done.lost
    );
    let records = Reader::open(&db).unwrap().resumes(&run).unwrap();
    assert_eq!(records.len(), 1);
    assert!(records[0].lost.is_empty(), "{records:#?}");
    assert_eq!(records[0].lost_usd, 0);
}

// ------------------------------------------------------------ R9

/// Link 0 (`zero`, shown as `display`) with one fallback (`one`, "Brain
/// One") on `draft`; `check` on a plain brain.
fn chained(zero: Arc<Brain>, display: &str, one: Arc<Brain>) -> RunPlan {
    let mut p = two_step(Brain::new().arc());
    p.steps[0].provider = zero;
    p.steps[0].display = display.into();
    p.steps[0].fallbacks = vec![ModelLink {
        account: "brain-1".into(),
        model: "model-one".into(),
        display: "Brain One".into(),
        provider: one,
        price: cloud(),
    }];
    p
}

/// A try of `draft` was left with run-log words that name a switch.
fn switched(r: &Reader) -> bool {
    calls_of_step(r, "draft").iter().any(|c| {
        c.left_words
            .as_ref()
            .map(am_store::person_words)
            .is_some_and(|w| w.contains("used fallback"))
    })
}

/// R9 (structured columns): link 0's display name holds "retried". Its
/// try failed transiently with a `Retry-After` past the wall clock, so it
/// was left at once with "…, and no time was left to retry it; used
/// fallback Brain One." (left_reason transient, tries 1 of 3), and the
/// kill came right after that settle. The resume goes on with the switch
/// (link 1, a `fallback` try), as the columns and the chain say, never a
/// retry on link 0 because the words hold "retried".
#[tokio::test]
async fn where_a_resume_goes_on_comes_from_the_columns_not_the_words() {
    let (_dir, db) = fresh_db();
    let zero = Brain::new()
        .account("brain-0")
        .fail_at(1, 503)
        .retry_after(30_000)
        .arc();
    let one = Brain::new().account("brain-1").arc();
    // A 5 s wall clock: a 30 s `Retry-After` cannot be waited for.
    let short = |zero: Arc<Brain>, one: Arc<Brain>| {
        let mut p = chained(zero, "Brain retried", one);
        p.steps[0].limits = wall_clock(Duration::from_secs(5));
        p
    };
    let run = kill_when(&db, &short(zero, one), None, switched).await;
    let left = journal(&db).calls.into_iter().find(|c| c.settled).unwrap();
    assert_eq!(left.left_reason, Some(am_store::LeftReason::Transient));
    assert!(
        left.left_words
            .as_ref()
            .map(am_store::person_words)
            .is_some_and(|w| w.contains("retried") && w.contains("used fallback")),
        "{left:?}"
    );

    let zero = Brain::new().account("brain-0").arc();
    let one = Brain::new().account("brain-1").arc();
    // A retry on link 0 would wait out its `Retry-After` (30 s, past the
    // wall clock): the resume is given 20 s.
    let done = tokio::time::timeout(
        Duration::from_secs(20),
        resumed(&db, &run, &short(zero.clone(), one.clone())),
    )
    .await
    .unwrap_or_else(|_| {
        panic!("the resume waited to retry link 0 (misrouted by the words), never switched")
    });

    assert_eq!(done.outcome.status, "succeeded", "{:?}", done.outcome);
    assert_eq!(zero.calls(), 0, "link 0 is not tried again");
    let j = journal(&db);
    let next = j
        .calls
        .iter()
        .find(|c| c.step_run_id == left.step_run_id && c.call_seq > left.call_seq)
        .unwrap();
    assert_eq!(next.account.as_deref(), Some("brain-1"));
    assert_eq!(next.try_kind, Some(am_store::TryKind::Fallback));
}

/// R9 (one audit entry per switch): killed between a switch's settle and
/// its `model.fallback_used` entry, and separately right after that entry:
/// after the resume the journal holds exactly one `model.fallback_used`.
#[tokio::test]
async fn a_switch_killed_before_or_after_its_audit_has_one_fallback_entry() {
    for after_audit in [false, true] {
        let (_dir, db) = fresh_db();
        let zero = Brain::new().account("brain-0").fail_at(1, 401).arc();
        let one = Brain::new().account("brain-1").arc();
        let run = kill_when(&db, &chained(zero, "Brain Zero", one), None, move |r| {
            let entries = audit(r)
                .into_iter()
                .filter(|e| e["action"] == am_engine::run::FALLBACK_USED)
                .count();
            if after_audit {
                entries == 1
            } else {
                switched(r) && entries == 0
            }
        })
        .await;

        let zero = Brain::new().account("brain-0").arc();
        let one = Brain::new().account("brain-1").arc();
        let done = resumed(&db, &run, &chained(zero.clone(), "Brain Zero", one.clone())).await;

        assert_eq!(
            done.outcome.status, "succeeded",
            "after audit {after_audit}: {:?}",
            done.outcome
        );
        assert_eq!(zero.calls(), 0, "after audit {after_audit}");
        let entries = journal(&db).entries(am_engine::run::FALLBACK_USED);
        assert_eq!(
            entries.len(),
            1,
            "after audit {after_audit}: one entry per switch: {entries:#?}"
        );
    }
}

// ------------------------------------------------------------ R10

/// R10 (Q4, AD-8): killed with `table_write` issued after turn 1 took about
/// 0.6 s; resumed on the same pinned hash with a 0.3 s wall clock (the
/// attempt is past its cap): the redo commits no row, the issued call is
/// closed `failed`, and the step fails at its wall clock.
#[tokio::test]
async fn a_redone_write_past_the_wall_clock_commits_no_row() {
    let (_dir, db) = fresh_db();
    let run = kill_when(
        &db,
        &two_step(Brain::new().delay(Duration::from_millis(600)).arc()),
        None,
        |r| {
            tools_of_step(r, "draft")
                .iter()
                .any(|t| t.status == "issued")
        },
    )
    .await;
    let brain = Brain::new().arc();
    let mut past = two_step(brain.clone());
    past.steps[0].limits = wall_clock(Duration::from_millis(300));

    let done = resumed(&db, &run, &past).await;

    assert_eq!(done.outcome.status, "failed", "{:?}", done.outcome);
    assert!(rows_of(&db, TABLE).is_empty(), "no row past the cap");
    assert_eq!(brain.calls(), 0);
    let j = journal(&db);
    let tools = j.tool_calls_of(&j.attempt("draft", 1).id);
    assert_eq!(tools[0].status, "failed", "{tools:#?}");
    let failure = failures(&db);
    assert!(
        failure
            .iter()
            .any(|f| f.body.words().contains("wall_clock")),
        "{failure:#?}"
    );
}

// ------------------------------------------------------------ R11

/// R11: a record whose lost call has a USD amount and no company amount
/// (a ledger row from before the company columns, 0013, summed as 0 under
/// the run's company currency): `agentic status` shows the record in USD
/// words, never "EUR 0". The record is written as the store holds such a
/// one (raw rows into `run_resumes` and `resume_lost_calls`, after the call
/// was marked lost), since today's reservations always carry a company
/// amount.
#[tokio::test]
async fn the_resume_line_never_shows_a_zero_company_amount_for_a_paid_loss() {
    let c = cli();
    let root = c.copy_of("resume");
    c.open_once(&root);
    let db = c.db(&root);
    let first = Brain::new().hang_before(1).arc();
    let run = kill_in_call(&db, &two_step(first.clone()), &first).await;
    let open = journal(&db).calls.into_iter().find(|c| !c.settled).unwrap();
    Store::open(&db)
        .unwrap()
        .writer()
        .exec(
            engine(),
            WriteCommand::MarkLost {
                call_id: open.id.clone(),
                left: None,
            },
        )
        .unwrap();
    let usd = Reader::open(&db)
        .unwrap()
        .ledger_for_run(&run)
        .unwrap()
        .into_iter()
        .find(|l| l.model_call_id == open.id)
        .unwrap()
        .settled_micro_usd
        .unwrap();
    assert!(usd > 0);
    {
        let conn = rusqlite::Connection::open(&db).unwrap();
        conn.execute(
            "INSERT INTO run_resumes (id, run_id, at, lost_usd, lost_company, currency) VALUES ('r11', ?1, '2026-12-01T09:00:00.000Z', ?2, 0, 'EUR')",
            rusqlite::params![run, usd],
        )
        .unwrap();
        conn.execute(
            "INSERT INTO resume_lost_calls (resume_id, call_id) VALUES ('r11', ?1)",
            rusqlite::params![open.id],
        )
        .unwrap();
    }

    let shown = c.status(&root);

    assert_eq!(shown.code, 0, "{}", shown.all());
    let line = shown
        .out
        .lines()
        .find(|l| l.contains("Resumed after restart"))
        .unwrap_or_else(|| panic!("the record line: {}", shown.all()));
    assert!(line.contains("lost 1 in-flight call"), "{line}");
    assert!(
        !line.contains("EUR 0"),
        "never 0 in the company currency: {line}"
    );
    assert!(line.contains("USD"), "falls back to USD words: {line}");
}
