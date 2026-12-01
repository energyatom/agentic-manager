//! Trust test (epic 3 story 9; AD-10 "Taint never launders", AD-27,
//! DR-129, DR-221; owner's point P4 and Q5 conditions (a) and (b), 2026-12-01;
//! matrix rows 27, 36 and 37; AC12): a resumed attempt reads every taint
//! from its committed journal rows, never from memory.
//!
//! - A tainted producer's output reaches the resumed step fenced, and the
//!   resumed attempt stays tainted (row 27).
//! - A tainted attempt killed mid-turn stays tainted after resume: its
//!   resumed reservations, its output, its row's after-image and every later
//!   step reading it are tainted, and the rebuilt conversation fences the
//!   untrusted parts (row 36).
//! - An untrusted tool result journaled just before the kill (before the
//!   next reservation would have raised the attempt) taints the resumed
//!   carry from its journaled `result_taint` (row 37, the plan's P4 fix).
//! - A saved tool turn never holds thinking text (Q5 (a), DR-221), and a
//!   saved tool result keeps its taint at rest (Q5 (b)).
//!
//! Kills are in process (`support/resume.rs`): nothing after the held
//! commit or the hanging call runs. No network, no real model. Written
//! before resume exists (tester, 2026-12-01).
#![forbid(unsafe_code)]

#[path = "../engine/support/mod.rs"]
mod support;

#[path = "../engine/support/resume.rs"]
mod resume_rig;

use std::path::{Path, PathBuf};
use std::sync::Arc;

use am_domain::{Part, Taint};
use am_engine::run::{RunPlan, StepPlan};
use am_store::Reader;
use am_testkit::FixtureTool;
use resume_rig::*;
use support::*;

/// The reasoning canary a thinking model streams (DR-221).
const THINKING: &str = "THINKING-CANARY-resume-91d2";

fn fresh_db() -> (tempfile::TempDir, PathBuf) {
    let dir = tempfile::tempdir().unwrap();
    let db = dir.path().join("state.db");
    (dir, db)
}

/// [`two_step`] with `draft` poisoned (an untrusted plan input).
fn poisoned_two_step(brain: Arc<Brain>) -> RunPlan {
    let mut p = two_step(brain);
    p.steps[0] = poisoned(p.steps[0].clone());
    p
}

/// `draft` reads with the fixture tool (an untrusted result), no table;
/// then `check`.
fn reading_two_step(brain: Arc<Brain>) -> RunPlan {
    let mut p = two_step(brain.clone());
    p.steps[0] = StepPlan {
        grants: [FixtureTool::NAME.to_string()].into_iter().collect(),
        table: None,
        ..p.steps[0].clone()
    };
    p
}

/// Every file under `dir`, as bytes.
fn files(dir: &Path) -> Vec<(PathBuf, Vec<u8>)> {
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

/// The `model_call.reserved` entries of the calls of `step_run`, as the
/// audit holds them.
fn reservations_of(j: &Journal, step_run: &str) -> Vec<serde_json::Value> {
    let ids: Vec<String> = j.calls_of(step_run).into_iter().map(|c| c.id).collect();
    j.entries("model_call.reserved")
        .into_iter()
        .filter(|e| ids.iter().any(|id| e.to_string().contains(id)))
        .collect()
}

/// Row 27 (DR-129): `draft` committed tainted; the run is killed while
/// `check`'s call is in flight. The resumed `check` request fences
/// `draft`'s output (`step:draft@1`, no trusted part), and `check` stays
/// tainted.
#[tokio::test]
async fn a_resumed_attempt_fences_a_tainted_producer() {
    let (_dir, db) = fresh_db();
    let first = Brain::new().hang_before(3).arc();
    let run = kill_in_call(&db, &poisoned_two_step(first.clone()), &first).await;
    let j = journal(&db);
    assert_eq!(j.attempt("draft", 1).taint, Taint::Tainted);
    assert_eq!(j.attempt("draft", 1).status, "succeeded");

    let brain = Brain::new().arc();
    let done = resumed(&db, &run, &poisoned_two_step(brain.clone())).await;

    assert_eq!(done.outcome.status, "succeeded", "{:?}", done.outcome);
    let request = &brain.requests()[0];
    let parts = user_parts(request);
    assert_eq!(fenced(&parts, "step:draft@1"), DRAFTED);
    assert!(no_trusted(&parts), "{parts:#?}");
    let j = journal(&db);
    assert_eq!(j.attempt("check", 1).taint, Taint::Tainted);
    for e in reservations_of(&j, &j.attempt("check", 1).id) {
        assert!(audited_tainted(&e["args"]["taint"]), "{e}");
    }
}

/// AC12 and row 36 (P4): `draft` tainted by a fixture-tainted input, killed
/// mid-turn (its second turn in flight). After resume: every reservation of
/// the resumed attempt is tainted; its output, its row and the row's
/// after-image are tainted; `check`, which reads it, is tainted; the
/// rebuilt conversation carries the poison only fenced.
#[tokio::test]
async fn a_tainted_step_stays_tainted_after_resume() {
    let (_dir, db) = fresh_db();
    let first = Brain::new().hang_after(2, 1).arc();
    let run = kill_in_call(&db, &poisoned_two_step(first.clone()), &first).await;

    let brain = Brain::new().arc();
    let done = resumed(&db, &run, &poisoned_two_step(brain.clone())).await;

    assert_eq!(done.outcome.status, "succeeded", "{:?}", done.outcome);
    let j = journal(&db);
    let draft = j.attempt("draft", 1);
    assert_eq!(draft.taint, Taint::Tainted);
    for e in reservations_of(&j, &draft.id) {
        assert!(
            audited_tainted(&e["args"]["taint"]),
            "every reservation: {e}"
        );
    }
    let row = only_row(&db, TABLE);
    assert_eq!(row.taint, Taint::Tainted);
    for image in history_of(&db, TABLE, &row.row_id) {
        assert_eq!(image.taint, Taint::Tainted);
    }
    assert_eq!(j.attempt("check", 1).taint, Taint::Tainted);
    let resumed_request = &brain.requests()[0];
    for part in carriers(resumed_request, POISON) {
        assert!(
            matches!(part, Part::Untrusted(_) | Part::ToolResult { .. }),
            "the poison only fenced: {part:#?}"
        );
    }
    assert!(
        !carriers(resumed_request, POISON).is_empty(),
        "the input is rebuilt"
    );
    let replies = Reader::open(&db).unwrap().turn_replies(&draft.id).unwrap();
    assert!(
        replies.iter().all(|r| r.taint == Taint::Tainted),
        "{replies:#?}"
    );
}

/// AC12 and row 37 (P4): a clean `draft` reads an untrusted tool result and
/// is killed right after the tool call's finish committed, before the next
/// reservation raised the attempt (its row is still clean). The journaled
/// `result_taint` taints the resumed carry: the resumed reservation, the
/// output and `check` are tainted, and the result reaches the model fenced
/// as a tool result.
#[tokio::test]
async fn a_journaled_untrusted_result_taints_the_resumed_carry() {
    let (_dir, db) = fresh_db();
    let tool = FixtureTool::new();
    let run = kill_when(
        &db,
        &reading_two_step(Brain::new().tool(FixtureTool::NAME).arc()),
        Some(tool.clone()),
        |r| {
            tools_of_step(r, "draft")
                .iter()
                .any(|t| t.status == "succeeded")
        },
    )
    .await;
    let j = journal(&db);
    let draft = j.attempt("draft", 1);
    assert_eq!(draft.taint, Taint::Clean, "the kill window: not raised yet");
    let result = j.tool_calls_of(&draft.id).remove(0);
    assert_eq!(result.result_taint, Some(Taint::Tainted));
    assert_eq!(result.result_text.as_deref(), Some(FixtureTool::RESULT));

    let brain = Brain::new().tool(FixtureTool::NAME).arc();
    let done = resume_with(
        &db,
        &run,
        &reading_two_step(brain.clone()),
        FixtureTool::new(),
    )
    .await
    .unwrap();

    assert_eq!(done.outcome.status, "succeeded", "{:?}", done.outcome);
    let j = journal(&db);
    let draft = j.attempt("draft", 1);
    assert_eq!(draft.taint, Taint::Tainted);
    let reservations = reservations_of(&j, &draft.id);
    let resumed_reservation = reservations.last().expect("the resumed turn's reservation");
    assert!(
        audited_tainted(&resumed_reservation["args"]["taint"]),
        "{resumed_reservation}"
    );
    assert_eq!(j.attempt("check", 1).taint, Taint::Tainted);
    let results = tool_results(&brain.requests()[0]);
    assert_eq!(results.len(), 1);
    assert_eq!(text_of(&results[0].1), FixtureTool::RESULT);
    assert_eq!(tool.calls(), 1, "the tool ran once, before the kill");
}

/// Q5 condition (a) (DR-221): a thinking model's tool turn is saved without
/// its thinking: the journaled reply holds only the answer text and the
/// tool calls; the canary is in no file at rest (store, WAL) and in no
/// resumed request.
#[tokio::test]
async fn a_saved_tool_turn_never_holds_thinking_text() {
    let (dir, db) = fresh_db();
    let first = Brain::new().thinking(THINKING).hang_after(2, 1).arc();
    let run = kill_in_call(&db, &two_step(first.clone()), &first).await;
    let draft = journal(&db).attempt("draft", 1);
    let replies = Reader::open(&db).unwrap().turn_replies(&draft.id).unwrap();
    assert_eq!(replies.len(), 1, "the tool turn was saved");
    assert_eq!(replies[0].text, "recording");
    assert!(!replies[0].tool_calls_json.contains(THINKING));

    let brain = Brain::new().thinking(THINKING).arc();
    let done = resumed(&db, &run, &two_step(brain.clone())).await;

    assert_eq!(done.outcome.status, "succeeded", "{:?}", done.outcome);
    for (path, bytes) in files(dir.path()) {
        assert!(
            !holds(&bytes, THINKING),
            "thinking at rest in {}",
            path.display()
        );
    }
    for request in brain.requests() {
        assert!(
            carriers(&request, THINKING).is_empty(),
            "thinking in a later prompt"
        );
    }
}

/// Q5 condition (b) (AD-10): a saved tool result keeps its taint at rest:
/// the column holds 1 as SQLite stores it, and a resume reads it back so.
#[tokio::test]
async fn a_saved_tool_result_keeps_its_taint_at_rest() {
    let (_dir, db) = fresh_db();
    let tool = FixtureTool::new();
    let run = kill_when(
        &db,
        &reading_two_step(Brain::new().tool(FixtureTool::NAME).arc()),
        Some(tool),
        |r| {
            tools_of_step(r, "draft")
                .iter()
                .any(|t| t.status == "succeeded")
        },
    )
    .await;
    let draft = journal(&db).attempt("draft", 1);

    let stored: i64 = rusqlite::Connection::open(&db)
        .unwrap()
        .query_row(
            "SELECT result_taint FROM tool_calls WHERE step_run_id = ?1",
            rusqlite::params![draft.id],
            |row| row.get(0),
        )
        .unwrap();

    assert_eq!(stored, 1);
    let brain = Brain::new().tool(FixtureTool::NAME).arc();
    resume_with(&db, &run, &reading_two_step(brain), FixtureTool::new())
        .await
        .unwrap();
    let after = journal(&db).tool_calls_of(&draft.id).remove(0);
    assert_eq!(after.result_taint, Some(Taint::Tainted));
}
