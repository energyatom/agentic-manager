//! Epic 3 story 11, matrix row 18 at the engine (AD-8, AD-9, AD-20; owner
//! answers of 2026-12-02: Q1 "if the process is already dead, mark the run
//! cancelled directly", Q2 "release at zero only when the journal proves
//! the call was never sent; if sending is uncertain, settle at the
//! reservation"): a stop is final or the run is resumable, never half.
//!
//! The `relay` engine twin (`support/resume.rs`'s `two_step`: `draft`
//! writes one row with `table_write`, then answers; `check` is one turn;
//! every call priced) runs in a child process re-executed from this test
//! binary. Its second call streams one delta and hangs; the child then
//! cancels its run token (a stop, as the holder's stop watcher does on
//! SIGTERM), and the engine commits its stop at the safe point. The child
//! holds (a marker file, then parks) right after the m-th journal commit
//! from the cancel on, and is SIGKILLed there; m = 0 kills it mid-stream,
//! before the cancel. After each kill:
//!
//! - the run is either unfinished (`running`, the in-flight call open, no
//!   step `cancelled`), or `cancelled` with no open reservation (no ledger
//!   row `reserved`, every call settled): never a `cancelled` step under a
//!   `running` run;
//! - an unfinished run is then stopped directly through the store as the
//!   owner (`agentic stop`'s direct path, D11): it ends `cancelled` with no
//!   open reservation, nothing is sent, and a call whose `sent` mark is not
//!   `no` (here `yes`) settles at its reservation and is never `released`;
//! - a later resume sends nothing.
//!
//! The API pinned here (tester, 2026-12-02; the plan's Code Map, "Names the
//! red-run tests compile against"):
//!
//! ```text
//! WriteCommand::StopRun { run_id: String, call: Option<StopCall> }   // Actor::Human only
//! WriteCommand::MarkSent { call_id: String }                          // System(engine)
//! CallRow.sent: Option<String>       // "no", "yes", None before 0019
//! CallRow.status                     // "released" for a release (sent = "no" only)
//! RunPlan.stopped_by: Actor          // support's `plan()` sets owner()
//! RunOutcome.status == "cancelled"   // a stopped run
//! ```
//!
//! No network, no real model. Written before the build (tester,
//! 2026-12-02).
#![forbid(unsafe_code)]
#![cfg(unix)]

#[path = "support/mod.rs"]
mod support;

#[path = "support/resume.rs"]
mod resume_rig;

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::time::Duration;

use am_engine::run::CommitProbe;
use am_store::{Reader, Store, WriteCommand};
use am_testkit::crash::{CrashChild, hold_here};
use resume_rig::*;
use support::*;
use tokio_util::sync::CancellationToken;

const DB: &str = "AM_E2E_STOP_CHILD_DB";
const MODE: &str = "AM_E2E_STOP_CHILD_MODE";
const MARKER: &str = "AM_E2E_STOP_CHILD_MARKER";
const STREAM: &str = "AM_E2E_STOP_CHILD_STREAM";
const CHILD: &str = "child_entry";
const WITHIN: Duration = Duration::from_secs(60);
/// The call that hangs: `draft`'s second turn (after its row is written).
const HANGING_CALL: usize = 2;

// ------------------------------------------------------------ the child

/// Counts the journal commits made after the stop (the cancel) and holds
/// at the `m`-th (never when `m` is 0).
struct AfterStop {
    stopped: Arc<AtomicBool>,
    seen: AtomicU64,
    hold_at: u64,
    marker: PathBuf,
}

impl AfterStop {
    fn on_commit(&self) -> u64 {
        if !self.stopped.load(Ordering::SeqCst) {
            return 0;
        }
        let k = self.seen.fetch_add(1, Ordering::SeqCst) + 1;
        if self.hold_at != 0 && k == self.hold_at {
            hold_here(&self.marker);
        }
        k
    }
}

/// Runs `two_step` whose second call hangs after one delta; once it hangs,
/// cancels the run (the stop) unless `stop` is false. `probe` sees every
/// commit. Returns the outcome's status.
async fn stopped_run(
    store: &Store,
    stream_marker: &Path,
    stop: bool,
    stopped: Arc<AtomicBool>,
    probe: CommitProbe,
) -> String {
    let brain = Brain::new()
        .marker(stream_marker)
        .hang_after(HANGING_CALL, 1)
        .arc();
    let plan = two_step(brain.clone());
    let token = CancellationToken::new();
    if stop {
        let token = token.clone();
        let brain = brain.clone();
        tokio::spawn(async move {
            brain.hangs().await;
            stopped.store(true, Ordering::SeqCst);
            token.cancel();
        });
    }
    am_engine::run::run_plan_probed(store, owner(), "manual", &plan, token, None, probe)
        .await
        .map(|o| o.status)
        .unwrap_or_else(|e| format!("error: {e}"))
}

/// Runs only inside the re-executed child; a no-op in a normal test run.
/// Mode `after:<m>`: the run is stopped once its call hangs, and the child
/// holds after the m-th commit from the stop on. Mode `stream`: the child
/// is killed mid-stream (at the brain's marker), never stopped.
#[test]
fn child_entry() {
    let Ok(db) = std::env::var(DB) else {
        return;
    };
    let db = PathBuf::from(db);
    let marker = PathBuf::from(std::env::var(MARKER).unwrap());
    let stream = PathBuf::from(std::env::var(STREAM).unwrap());
    let mode = std::env::var(MODE).unwrap();
    let rt = tokio::runtime::Runtime::new().unwrap();
    rt.block_on(async {
        let store = Store::open(&db).unwrap();
        let stopped = Arc::new(AtomicBool::new(false));
        let (stop, hold_at) = match mode.strip_prefix("after:") {
            Some(m) => (true, m.parse::<u64>().unwrap()),
            None => (false, 0),
        };
        let after = Arc::new(AfterStop {
            stopped: stopped.clone(),
            seen: AtomicU64::new(0),
            hold_at,
            marker: marker.clone(),
        });
        let probe: CommitProbe = Arc::new(move |_k: u64| {
            after.on_commit();
        });
        let status = stopped_run(&store, &stream, stop, stopped, probe).await;
        println!("child ended: {status}");
    });
}

// ------------------------------------------------------------ the parent

/// How many journal commits a stopped `relay` run makes from the stop on
/// (in this process; the stop's own transaction included).
async fn commits_of_a_stop() -> u64 {
    let dir = tempfile::tempdir().unwrap();
    let db = dir.path().join("state.db");
    let store = Store::open(&db).unwrap();
    let stopped = Arc::new(AtomicBool::new(false));
    let after = Arc::new(AfterStop {
        stopped: stopped.clone(),
        seen: AtomicU64::new(0),
        hold_at: 0,
        marker: dir.path().join("never"),
    });
    let seen = after.clone();
    let probe: CommitProbe = Arc::new(move |_k: u64| {
        seen.on_commit();
    });
    let status = stopped_run(&store, &dir.path().join("stream"), true, stopped, probe).await;
    assert_eq!(status, "cancelled", "a stopped run ends cancelled");
    let n = after.seen.load(Ordering::SeqCst);
    assert!(n >= 1, "the stop commits at least once: {n}");
    n
}

/// Spawns the child on `db` in `mode` and SIGKILLs it at its hold.
fn kill_child(db: &Path, mode: &str) {
    let id = uuid::Uuid::now_v7();
    let marker = db.with_extension(format!("hold-{id}"));
    let stream = db.with_extension(format!("stream-{id}"));
    let hold = if mode == "stream" {
        stream.clone()
    } else {
        marker.clone()
    };
    let mut child = CrashChild::spawn(
        CHILD,
        &[
            (DB, db.to_string_lossy().into_owned()),
            (MARKER, marker.to_string_lossy().into_owned()),
            (STREAM, stream.to_string_lossy().into_owned()),
            (MODE, mode.to_string()),
        ],
    );
    child.kill_when(&hold, WITHIN);
}

/// The ledger row of `call`.
fn ledger_of(reader: &Reader, run: &str, call: &str) -> am_store::LedgerRow {
    reader
        .ledger_for_run(run)
        .unwrap()
        .into_iter()
        .find(|l| l.model_call_id == call)
        .unwrap_or_else(|| panic!("no ledger row for {call}"))
}

/// A cancelled run holds no open reservation, no running or waiting step,
/// and no call settled any way but its terms allow: a call whose `sent`
/// mark is not `no` is never released and, with no usage, settles at its
/// reservation in both currencies.
fn assert_cleanly_final(db: &Path, run: &str, what: &str) {
    let reader = Reader::open(db).unwrap();
    assert_eq!(
        reader.run(run).unwrap().unwrap().status,
        "cancelled",
        "{what}: the run is cancelled"
    );
    let ledger = reader.ledger_for_run(run).unwrap();
    assert!(
        ledger.iter().all(|l| l.state != "reserved"),
        "{what}: no reservation is left open: {ledger:#?}"
    );
    let calls = reader.calls_for_run(run).unwrap();
    assert!(
        calls.iter().all(|c| c.settled),
        "{what}: every call settled: {calls:#?}"
    );
    for c in &calls {
        if c.sent.as_deref() != Some("no") {
            assert_ne!(
                c.status, "released",
                "{what}: a call that may have been sent is never released: {c:#?}"
            );
        }
        if c.status == "released" {
            let l = ledger_of(&reader, run, &c.id);
            assert_eq!(l.settled_micro_usd, Some(0), "{what}: released at 0");
            assert_eq!(l.settled_micro_company, Some(0), "{what}: released at 0");
        }
    }
    let steps = reader.steps(run).unwrap();
    assert!(
        steps
            .iter()
            .all(|s| s.status != "running" && s.status != "waiting_human"),
        "{what}: nothing runs or waits: {steps:#?}"
    );
    assert!(
        steps.iter().any(|s| s.status == "cancelled"),
        "{what}: the stopped step is cancelled: {steps:#?}"
    );
}

/// What a kill left: either unfinished with its call open and nothing
/// cancelled, or cleanly final. Returns whether it is unfinished.
fn assert_resumable_or_final(db: &Path, run: &str, what: &str) -> bool {
    let reader = Reader::open(db).unwrap();
    let row = reader.run(run).unwrap().unwrap();
    match row.status.as_str() {
        "cancelled" => {
            assert_cleanly_final(db, run, what);
            false
        }
        "running" => {
            let steps = reader.steps(run).unwrap();
            assert!(
                steps.iter().all(|s| s.status != "cancelled"),
                "{what}: never a cancelled step under a running run: {steps:#?}"
            );
            let open: Vec<_> = reader
                .calls_for_run(run)
                .unwrap()
                .into_iter()
                .filter(|c| !c.settled)
                .collect();
            assert_eq!(open.len(), 1, "{what}: the in-flight call is open");
            assert_eq!(
                open[0].sent.as_deref(),
                Some("yes"),
                "{what}: the call in flight was marked sent before its stream"
            );
            true
        }
        other => panic!("{what}: the run is neither running nor cancelled: {other}"),
    }
}

/// `agentic stop`'s direct path: `StopRun` as the owner, no call given.
fn stop_directly(db: &Path, run: &str) {
    let store = Store::open(db).unwrap();
    store
        .writer()
        .exec(
            owner(),
            WriteCommand::StopRun {
                run_id: run.to_string(),
                calls: vec![],
                by: am_store::StopBy::Direct,
                nonce: None,
            },
        )
        .unwrap_or_else(|e| panic!("the direct stop of {run}: {e}"));
}

/// After a stop, a resume sends nothing and the run stays cancelled.
async fn assert_never_resent(db: &Path, run: &str, what: &str) {
    let brain = Brain::new().arc();
    let store = Store::open(db).unwrap();
    let resumed = am_engine::resume::resume_run(
        &store,
        run,
        &two_step(brain.clone()),
        CancellationToken::new(),
        owner(),
    )
    .await;
    if let Ok(r) = &resumed {
        assert_ne!(r.outcome.status, "succeeded", "{what}: {r:?}");
    }
    assert_eq!(brain.calls(), 0, "{what}: nothing is sent after a stop");
    assert_eq!(
        Reader::open(db).unwrap().run(run).unwrap().unwrap().status,
        "cancelled",
        "{what}: still cancelled"
    );
}

// ------------------------------------------------------------ K1

/// K1, matrix row 18: the holder is SIGKILLed mid-stream (m = 0) and at
/// each commit m = 1..last from the stop on. Each kill leaves the run
/// resumable (running, its call open and marked sent) or cleanly final
/// (cancelled, no open reservation); an unfinished one is then cancelled
/// directly under the store as the owner, with nothing sent and the call
/// marked sent settled at its reservation, never released; a resume after
/// either sends nothing.
#[tokio::test(flavor = "multi_thread")]
async fn a_kill_at_every_commit_of_a_stop_leaves_the_run_resumable_or_final() {
    let last = commits_of_a_stop().await;
    let mut modes = vec!["stream".to_string()];
    modes.extend((1..=last).map(|m| format!("after:{m}")));
    for mode in modes {
        let dir = tempfile::tempdir().unwrap();
        let db = dir.path().join("state.db");
        kill_child(&db, &mode);
        let run = the_run(&db);
        let what = format!("kill at {mode}");

        let open = {
            let reader = Reader::open(&db).unwrap();
            reader
                .calls_for_run(&run)
                .unwrap()
                .into_iter()
                .find(|c| !c.settled)
        };
        let unfinished = assert_resumable_or_final(&db, &run, &what);
        if mode == "stream" {
            assert!(unfinished, "{what}: killed before any stop, so unfinished");
        }
        if unfinished {
            stop_directly(&db, &run);
            assert_cleanly_final(&db, &run, &format!("{what}, then stopped"));
            let call = open.expect("the open call");
            let reader = Reader::open(&db).unwrap();
            let after = reader
                .calls_for_run(&run)
                .unwrap()
                .into_iter()
                .find(|c| c.id == call.id)
                .unwrap();
            assert_ne!(after.status, "released", "{what}: {after:#?}");
            let l = ledger_of(&reader, &run, &call.id);
            assert_eq!(
                l.settled_micro_usd,
                Some(l.reserved_micro_usd),
                "{what}: settled at the reservation"
            );
            assert_eq!(l.settled_micro_company, l.reserved_micro_company, "{what}");
        }
        assert_eq!(rows_of(&db, TABLE).len(), 1, "{what}: draft's row, once");
        assert_never_resent(&db, &run, &what).await;
    }
}

// ------------------------------------------------------------ K2

/// K2 (Q2, uncertain, at the outer surface): killed right after the commit
/// that marks a call `sent = yes` (before its stream; the provider was not
/// called yet, but the journal cannot prove it), then stopped directly as
/// the owner: the call is settled at its reservation (lost or settled, in
/// both currencies), never released, and nothing is sent.
#[tokio::test(flavor = "multi_thread")]
async fn a_kill_after_the_sent_mark_then_stop_settles_at_the_reservation_not_released() {
    let dir = tempfile::tempdir().unwrap();
    let db = dir.path().join("state.db");
    let brain = Brain::new().arc();
    let run = kill_when(&db, &two_step(brain.clone()), None, |reader: &Reader| {
        reader.runs().unwrap().iter().any(|r| {
            reader
                .calls_for_run(&r.id)
                .unwrap()
                .iter()
                .any(|c| c.sent.as_deref() == Some("yes") && !c.settled)
        })
    })
    .await;
    assert_eq!(
        brain.calls(),
        0,
        "the mark commits before the stream, so the provider was not called yet"
    );
    let marked = {
        let reader = Reader::open(&db).unwrap();
        let open: Vec<_> = reader
            .calls_for_run(&run)
            .unwrap()
            .into_iter()
            .filter(|c| !c.settled)
            .collect();
        assert_eq!(open.len(), 1, "{open:#?}");
        assert_eq!(open[0].sent.as_deref(), Some("yes"));
        open[0].clone()
    };

    stop_directly(&db, &run);

    assert_cleanly_final(&db, &run, "after the sent mark");
    let reader = Reader::open(&db).unwrap();
    let call = reader
        .calls_for_run(&run)
        .unwrap()
        .into_iter()
        .find(|c| c.id == marked.id)
        .unwrap();
    assert!(
        call.status == "lost" || call.status == "settled",
        "settled at the reservation, never released: {call:#?}"
    );
    assert!(call.settled);
    let l = ledger_of(&reader, &run, &call.id);
    assert_eq!(l.settled_micro_usd, Some(l.reserved_micro_usd));
    assert_eq!(l.settled_micro_company, l.reserved_micro_company);
    assert!(l.reserved_micro_usd > 0, "a priced call: {l:#?}");
    let j = journal(&db);
    assert!(
        j.entries("model_call.released").is_empty(),
        "no release is audited: {:#?}",
        j.actions()
    );
    assert_never_resent(&db, &run, "after the sent mark").await;
}
