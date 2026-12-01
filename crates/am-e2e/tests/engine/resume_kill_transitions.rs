//! Epic 3 story 9, the ticket's verify (AC1, AC9's engine twin, AC10,
//! AC13; matrix rows 3, 4, 6, 21, 31, 32 and 39; AD-8, AD-9; owner Q1, Q2,
//! Q5): the `relay` run (its engine twin, `support/resume.rs`'s
//! `two_step`: `draft` writes one row with `table_write`, then answers;
//! `check` is one turn; every call priced) is run on FakeLlm-like scripted
//! answers in a child process re-executed from this test binary (as spike
//! c2 does: the shipped `agentic` wires no fake model), killed with SIGKILL
//! (`Child::kill`) at a held point, and resumed with
//! `am_engine::resume::resume_run` in this process.
//!
//! The holds: after each journal commit N = 1..last (the test-only commit
//! probe, am-testkit's `HoldAfterCommit`), mid-stream (the call hangs after
//! one delta), before a call, after a tool turn's settle, and between
//! `table_write`'s `issued` and its row write. Random kills from outside
//! would be flaky; a hold writes a marker file, then parks, and the parent
//! kills the child once the marker exists.
//!
//! What these tests pin of am-testkit (tester, 2026-12-01; the plan's Code
//! Map, "CrashChild helpers"):
//!
//! ```text
//! am_testkit::crash::CrashChild::spawn(test: &str, env: &[(&str, String)]) -> CrashChild
//!     re-executes the current test binary with `--exact <test> --nocapture
//!     --test-threads=1` and `env`
//! CrashChild::kill_when(&mut self, marker: &Path, within: Duration)
//!     waits for the marker (panics if the child exits first or the time
//!     passes), then SIGKILLs the child (`Child::kill`) and reaps it
//! CrashChild::wait_success(self, within: Duration)
//! am_testkit::crash::HoldAfterCommit::new(n: u64, marker: PathBuf) -> HoldAfterCommit
//! HoldAfterCommit::on_commit(&self, k: u64)       // at k == n: hold_here(marker)
//! am_testkit::crash::hold_here(marker: &Path) -> !  // writes the marker, parks for ever
//! ```
//!
//! No network, no real model. Written before resume exists (tester,
//! 2026-12-01).
#![forbid(unsafe_code)]
#![cfg(unix)]

#[path = "support/mod.rs"]
mod support;

#[path = "support/resume.rs"]
mod resume_rig;

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Duration;

use am_engine::run::CommitProbe;
use am_store::{Reader, Store};
use am_testkit::crash::{CrashChild, HoldAfterCommit, hold_here};
use resume_rig::*;
use support::*;
use tokio_util::sync::CancellationToken;

const DB: &str = "AM_E2E_RESUME_CHILD_DB";
const MODE: &str = "AM_E2E_RESUME_CHILD_MODE";
const HOLD: &str = "AM_E2E_RESUME_CHILD_HOLD";
const HANG: &str = "AM_E2E_RESUME_CHILD_HANG";
const MARKER: &str = "AM_E2E_RESUME_CHILD_MARKER";
const CHILD: &str = "child_entry";
const WITHIN: Duration = Duration::from_secs(60);

// ------------------------------------------------------------ the child

/// Runs only inside the re-executed child; a no-op in a normal test run.
#[test]
fn child_entry() {
    let Ok(db) = std::env::var(DB) else {
        return;
    };
    let db = PathBuf::from(db);
    let marker = PathBuf::from(std::env::var(MARKER).unwrap());
    let mut brain = Brain::new().marker(&marker);
    if let Ok(hang) = std::env::var(HANG) {
        let w: Vec<usize> = hang.split(':').map(|n| n.parse().unwrap()).collect();
        brain = brain.hang_after(w[0], w[1]);
    }
    let brain = brain.arc();
    let plan = two_step(brain);
    let probe: CommitProbe = match std::env::var(HOLD).unwrap_or_default().as_str() {
        "" | "none" => no_probe(),
        "issued" => {
            let db = db.clone();
            let marker = marker.clone();
            Arc::new(move |_k: u64| {
                let reader = Reader::open(&db).unwrap();
                if tools_of_step(&reader, "draft")
                    .iter()
                    .any(|t| t.status == "issued")
                {
                    hold_here(&marker);
                }
            })
        }
        n => {
            let hold = HoldAfterCommit::new(n.parse().unwrap(), marker.clone());
            Arc::new(move |k: u64| hold.on_commit(k))
        }
    };
    let rt = tokio::runtime::Runtime::new().unwrap();
    rt.block_on(async {
        let store = Store::open(&db).unwrap();
        let mode = std::env::var(MODE).unwrap_or_default();
        let status = match mode.strip_prefix("resume:") {
            Some(run) => am_engine::resume::resume_run_probed(
                &store,
                run,
                &plan,
                CancellationToken::new(),
                owner(),
                None,
                probe,
            )
            .await
            .map(|r| r.outcome.status),
            None => am_engine::run::run_plan_probed(
                &store,
                owner(),
                "manual",
                &plan,
                CancellationToken::new(),
                None,
                probe,
            )
            .await
            .map(|o| o.status),
        };
        println!("child ended: {status:?}");
    });
}

// ------------------------------------------------------------ the parent

struct Kill {
    hold: Option<String>,
    hang: Option<(usize, usize)>,
    resume_of: Option<String>,
}

impl Kill {
    fn at_commit(n: u64) -> Kill {
        Kill {
            hold: Some(n.to_string()),
            hang: None,
            resume_of: None,
        }
    }
    fn when_issued() -> Kill {
        Kill {
            hold: Some("issued".into()),
            hang: None,
            resume_of: None,
        }
    }
    fn mid_stream(call: usize) -> Kill {
        Kill {
            hold: None,
            hang: Some((call, 1)),
            resume_of: None,
        }
    }
    fn resuming(self, run: &str) -> Kill {
        Kill {
            resume_of: Some(run.to_string()),
            ..self
        }
    }
}

/// Spawns the child on `db` with `kill`'s hold and SIGKILLs it at the hold.
fn kill_child(db: &Path, kill: Kill) {
    let marker = db.with_extension(format!("hold-{}", uuid::Uuid::now_v7()));
    let mut env = vec![
        (DB, db.to_string_lossy().into_owned()),
        (MARKER, marker.to_string_lossy().into_owned()),
        (HOLD, kill.hold.unwrap_or_else(|| "none".into())),
    ];
    if let Some((call, deltas)) = kill.hang {
        env.push((HANG, format!("{call}:{deltas}")));
    }
    if let Some(run) = kill.resume_of {
        env.push((MODE, format!("resume:{run}")));
    }
    let mut child = CrashChild::spawn(CHILD, &env);
    child.kill_when(&marker, WITHIN);
}

/// How many journal commits a clean `relay` run makes.
async fn commits_of_a_clean_run() -> u64 {
    let dir = tempfile::tempdir().unwrap();
    let db = dir.path().join("state.db");
    let count = Arc::new(AtomicU64::new(0));
    let seen = count.clone();
    let store = Store::open(&db).unwrap();
    let out = am_engine::run::run_plan_probed(
        &store,
        owner(),
        "manual",
        &two_step(Brain::new().arc()),
        CancellationToken::new(),
        None,
        Arc::new(move |k: u64| {
            seen.fetch_max(k, Ordering::SeqCst);
        }),
    )
    .await
    .unwrap();
    assert_eq!(out.status, "succeeded", "{out:?}");
    let n = count.load(Ordering::SeqCst);
    assert!(n >= 8, "a relay run makes several commits: {n}");
    n
}

/// After a kill: resumes the run in this process when it is unfinished.
async fn resume_after(db: &Path) -> String {
    let run = the_run(db);
    let row = Reader::open(db).unwrap().run(&run).unwrap().unwrap();
    if row.finished_at.is_none() {
        let done = resumed(db, &run, &two_step(Brain::new().arc())).await;
        assert_eq!(done.outcome.status, "succeeded", "{:?}", done.outcome);
    }
    run
}

/// The ticket's invariants after any kill and resume (AC1, AC10, AC13).
fn assert_completed_once(db: &Path, run: &str, what: &str) {
    let reader = Reader::open(db).unwrap();
    assert_eq!(
        reader.run(run).unwrap().unwrap().status,
        "succeeded",
        "{what}: the run ends succeeded"
    );
    assert_eq!(
        rows_of(db, TABLE).len(),
        1,
        "{what}: one row per table_write"
    );
    let calls = reader.calls_for_run(run).unwrap();
    let lost: BTreeSet<String> = calls
        .iter()
        .filter(|c| c.status == "lost")
        .map(|c| c.id.clone())
        .collect();
    let recorded: BTreeSet<String> = reader
        .resumes(run)
        .unwrap()
        .into_iter()
        .flat_map(|r| r.lost)
        .collect();
    assert_eq!(recorded, lost, "{what}: the records name each lost call");
    let mut served: BTreeMap<(String, Option<i64>), usize> = BTreeMap::new();
    for c in calls.iter().filter(|c| c.status != "lost") {
        *served.entry((c.step_run_id.clone(), c.turn)).or_default() += 1;
    }
    for (turn, n) in &served {
        assert_eq!(*n, 1, "{what}: no settled call was re-sent ({turn:?})");
    }
    assert!(
        calls.iter().all(|c| c.settled),
        "{what}: every call settled"
    );
    let steps = reader.steps(run).unwrap();
    assert_eq!(steps.len(), 2, "{what}: no new attempt: {steps:#?}");
}

// ------------------------------------------------------------ AC1

/// AC1, the ticket's verify: killed after each journal commit N = 1..last
/// and resumed each time, the run ends `succeeded` with one row, each kill
/// lost at most the one open call (named by the record), and no settled
/// call was re-sent.
#[tokio::test(flavor = "multi_thread")]
async fn every_transition_killed_and_resumed_completes_once() {
    let last = commits_of_a_clean_run().await;
    for n in 1..=last {
        let dir = tempfile::tempdir().unwrap();
        let db = dir.path().join("state.db");
        kill_child(&db, Kill::at_commit(n));
        let lost_open = Reader::open(&db)
            .unwrap()
            .calls_for_run(&the_run(&db))
            .unwrap()
            .iter()
            .filter(|c| !c.settled)
            .count();
        assert!(lost_open <= 1, "commit {n}: at most one call open");

        let run = resume_after(&db).await;

        assert_completed_once(&db, &run, &format!("commit {n}"));
        let lost = Reader::open(&db)
            .unwrap()
            .calls_for_run(&run)
            .unwrap()
            .iter()
            .filter(|c| c.status == "lost")
            .count();
        assert_eq!(lost, lost_open, "commit {n}: only the open call was lost");
    }
}

/// Row 4 and AC1: killed mid-stream (one delta of `draft`'s second turn):
/// only that call is lost and re-issued; turn 1 and its tool call are not.
#[tokio::test(flavor = "multi_thread")]
async fn mid_stream_kill_reissues_only_the_open_call() {
    let dir = tempfile::tempdir().unwrap();
    let db = dir.path().join("state.db");
    kill_child(&db, Kill::mid_stream(2));
    let open: Vec<_> = journal(&db)
        .calls
        .into_iter()
        .filter(|c| !c.settled)
        .collect();
    assert_eq!(open.len(), 1);

    let run = resume_after(&db).await;

    assert_completed_once(&db, &run, "mid-stream");
    let j = journal(&db);
    let lost: Vec<_> = j.calls.iter().filter(|c| c.status == "lost").collect();
    assert_eq!(lost.len(), 1);
    assert_eq!(lost[0].id, open[0].id);
    assert_eq!(lost[0].turn, Some(2));
    let draft = j.attempt("draft", 1);
    assert_eq!(j.tool_calls_of(&draft.id).len(), 1, "the tool ran once");
}

/// Row 6 (P5): killed between `table_write`'s `issued` and its row write:
/// the row is written once.
#[tokio::test(flavor = "multi_thread")]
async fn mid_table_write_kill_writes_the_row_once() {
    let dir = tempfile::tempdir().unwrap();
    let db = dir.path().join("state.db");
    kill_child(&db, Kill::when_issued());
    assert!(rows_of(&db, TABLE).is_empty());

    let run = resume_after(&db).await;

    assert_completed_once(&db, &run, "mid table_write");
    let row = only_row(&db, TABLE);
    assert_eq!(history_of(&db, TABLE, &row.row_id).len(), 1);
}

// ------------------------------------------------------------ AC10, P2

/// AC10 and row 32 (P2): after each kill and resume, the ledger's settled
/// totals equal the call list: each served try at its reserved terms, each
/// lost try at its reservation, in USD and the company currency.
#[tokio::test(flavor = "multi_thread")]
async fn ledger_totals_equal_the_call_list_after_every_kill() {
    let last = commits_of_a_clean_run().await;
    for n in 1..=last {
        let dir = tempfile::tempdir().unwrap();
        let db = dir.path().join("state.db");
        kill_child(&db, Kill::at_commit(n));
        let run = resume_after(&db).await;
        assert_ledger_reconciles(&db, &run);
    }
    let dir = tempfile::tempdir().unwrap();
    let db = dir.path().join("state.db");
    kill_child(&db, Kill::mid_stream(1));
    let run = resume_after(&db).await;
    assert_ledger_reconciles(&db, &run);
}

/// AC10 (P2): after any resume no ledger row is `reserved`, and each lost
/// call was settled once (one `model_call.lost`-or-settled audit entry).
#[tokio::test(flavor = "multi_thread")]
async fn no_reservation_is_left_open_after_resume() {
    for kill in [
        Kill::mid_stream(1),
        Kill::mid_stream(2),
        Kill::mid_stream(3),
        Kill::when_issued(),
    ] {
        let dir = tempfile::tempdir().unwrap();
        let db = dir.path().join("state.db");
        kill_child(&db, kill);
        let run = resume_after(&db).await;
        let reader = Reader::open(&db).unwrap();
        let ledger = reader.ledger_for_run(&run).unwrap();
        assert!(
            ledger.iter().all(|l| l.state == "settled"),
            "no reservation is left open: {ledger:#?}"
        );
        let j = journal(&db);
        for lost in j.calls.iter().filter(|c| c.status == "lost") {
            let settlements = j
                .audit
                .iter()
                .filter(|e| {
                    e.to_string().contains(&lost.id)
                        && e["action"]
                            .as_str()
                            .is_some_and(|a| a.contains("lost") || a.contains("settled"))
                })
                .count();
            assert_eq!(settlements, 1, "settled exactly once: {}", lost.id);
        }
    }
}

// ------------------------------------------------------------ row 21

/// Row 21 (P2) and review round 2, R1 (Q2's "re-sent once" holds per
/// turn): killed mid-stream in `draft`'s turn 2, then killed again (SIGKILL,
/// a second child) during that turn's re-send: each kill lost its own
/// in-flight call and each is named by one record; the last resume does not
/// send turn 2 a third time: the step and the run fail in words with a
/// Failure item, no model call, and the ledger reconciles.
#[tokio::test(flavor = "multi_thread")]
async fn killed_twice_in_one_turn_fails_the_step_in_words() {
    let dir = tempfile::tempdir().unwrap();
    let db = dir.path().join("state.db");
    kill_child(&db, Kill::mid_stream(2));
    let run = the_run(&db);
    // The resumed child's first call is the re-send of draft's turn 2.
    kill_child(&db, Kill::mid_stream(1).resuming(&run));

    let brain = Brain::new().arc();
    let done = resumed(&db, &run, &two_step(brain.clone())).await;

    assert_eq!(done.outcome.status, "failed", "{:?}", done.outcome);
    assert!(
        done.outcome
            .reason
            .as_deref()
            .is_some_and(|r| !r.is_empty()),
        "the step fails in words: {:?}",
        done.outcome
    );
    assert_eq!(brain.calls(), 0, "turn 2 is not sent a third time");
    let j = journal(&db);
    let lost: Vec<_> = j.calls.iter().filter(|c| c.status == "lost").collect();
    assert_eq!(lost.len(), 2, "{:#?}", j.calls);
    assert!(lost.iter().all(|c| c.turn == Some(2)));
    assert!(j.calls.iter().all(|c| c.settled), "every call settled");
    assert_eq!(
        j.items
            .iter()
            .filter(|i| i.kind == am_domain::InboxKind::Failure)
            .count(),
        1,
        "{:#?}",
        j.items
    );
    let records = Reader::open(&db).unwrap().resumes(&run).unwrap();
    // The resume in the second child recorded the first kill's call; the
    // last resume, here, the second kill's (the re-send).
    assert_eq!(records.len(), 2, "one record per resume: {records:#?}");
    assert_eq!(records[0].lost.len(), 1);
    assert_eq!(records[1].lost.len(), 1);
    assert_ne!(records[0].lost, records[1].lost);
    assert_eq!(rows_of(&db, TABLE).len(), 1, "turn 1's row, once");
    assert_ledger_reconciles(&db, &run);
}

// ------------------------------------------------------------ AC13, P5

/// AC13 and row 39 (P5): killed between `issued` and the row write, then
/// killed again the same way while the first resume redoes it: exactly one
/// row (and one after-image) after the final resume.
#[tokio::test(flavor = "multi_thread")]
async fn an_uncommitted_table_write_is_done_once_across_two_kills() {
    let dir = tempfile::tempdir().unwrap();
    let db = dir.path().join("state.db");
    kill_child(&db, Kill::when_issued());
    let run = the_run(&db);
    kill_child(&db, Kill::when_issued().resuming(&run));
    assert!(
        rows_of(&db, TABLE).len() <= 1,
        "the store's key refuses a second row even across kills"
    );

    let run = resume_after(&db).await;

    assert_completed_once(&db, &run, "two kills mid table_write");
    let row = only_row(&db, TABLE);
    assert_eq!(history_of(&db, TABLE, &row.row_id).len(), 1);
    let j = journal(&db);
    let draft = j.attempt("draft", 1);
    assert_eq!(
        j.tool_calls_of(&draft.id).len(),
        1,
        "one tool call, done once"
    );
}

// ------------------------------------------------------------ AC9's twin, P1

/// AC9's engine twin (P1): over every kill point, the audit's status trail
/// of each attempt never moves it back to `queued` once started, and resume
/// never makes a new attempt: each attempt that was `running` at the kill
/// ends `succeeded` as the same row.
#[tokio::test(flavor = "multi_thread")]
async fn no_attempt_ever_moves_back_to_queued() {
    let last = commits_of_a_clean_run().await;
    for n in 1..=last {
        let dir = tempfile::tempdir().unwrap();
        let db = dir.path().join("state.db");
        kill_child(&db, Kill::at_commit(n));
        let running: Vec<String> = {
            let reader = Reader::open(&db).unwrap();
            reader
                .steps(&the_run(&db))
                .unwrap()
                .into_iter()
                .filter(|s| s.status == "running")
                .map(|s| s.id)
                .collect()
        };
        let run = resume_after(&db).await;
        let j = journal(&db);
        for s in &j.steps {
            let trail: Vec<&serde_json::Value> = j
                .audit
                .iter()
                .filter(|e| e.to_string().contains(&s.id))
                .collect();
            let started = trail
                .iter()
                .position(|e| e["action"] == "step.started")
                .unwrap_or_else(|| panic!("commit {n}: {} never started", s.id));
            for e in &trail[started + 1..] {
                assert_ne!(
                    e["args"]["status"], "queued",
                    "commit {n}: attempt {} moved back to queued: {e}",
                    s.id
                );
            }
        }
        for id in running {
            let row = j.steps.iter().find(|s| s.id == id).unwrap();
            assert_eq!(row.status, "succeeded", "commit {n}: the same row goes on");
        }
        assert_eq!(j.steps.len(), 2, "commit {n}: no new attempt");
        assert_eq!(the_run(&db), run);
    }
}
